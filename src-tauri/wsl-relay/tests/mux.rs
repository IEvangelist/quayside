//! The multiplexer microVM sandboxes run (`quayside-wsl-relay mux`), driven over its standard
//! input and output the way Quayside drives it. Where this computer has Perl, each scenario runs on
//! the Perl multiplexer it replaced too (`mux.pl`), and the two have to hear the same.
#![cfg(target_os = "linux")]

use std::{
    fmt::Debug,
    io::{Read, Write},
    net::TcpListener,
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use quayside_wsl_relay::mux::{Frame, HELLO, MAX_PAYLOAD, Reader, Start, encode, status};

const WAIT: Duration = Duration::from_secs(15);

/// One multiplexer, a process the test talks to over pipes.
struct Mux {
    child: Child,
    stdin: Option<ChildStdin>,
    frames: mpsc::Receiver<Frame>,
    /// Frames for other streams that came while the test waited for one.
    held: Vec<Frame>,
    largest: mpsc::Receiver<usize>,
}

impl Mux {
    fn ours() -> Mux {
        Mux::spawn(Command::new(env!("CARGO_BIN_EXE_quayside-wsl-relay")).arg("mux"))
    }

    /// The Perl multiplexer, where this computer has Perl.
    fn perl() -> Option<Mux> {
        Command::new("perl").args(["-e", "use POSIX; use Fcntl; use Socket;"]).status().ok().filter(|s| s.success())?;
        Some(Mux::spawn(Command::new("perl").arg("-X").arg("-e").arg(include_str!("mux.pl"))))
    }

    fn spawn(command: &mut Command) -> Mux {
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("the multiplexer starts");
        let mut stdout = child.stdout.take().unwrap();
        let (tx, frames) = mpsc::channel();
        let (sizes, largest) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = Reader::new(MAX_PAYLOAD + 1024);
            let mut buf = vec![0; 1 << 16];
            let mut most = 0;
            while let Ok(n @ 1..) = stdout.read(&mut buf) {
                for frame in reader.push(&buf[..n]).expect("frames Quayside can read") {
                    most = most.max(frame.payload.len());
                    let _ = sizes.send(most);
                    if tx.send(frame).is_err() {
                        return;
                    }
                }
            }
        });
        let mut mux = Mux { child, stdin: None, frames, held: Vec::new(), largest };
        mux.stdin = mux.child.stdin.take();
        let hello = mux.frames.recv_timeout(WAIT).expect("a hello");
        assert_eq!((hello.kind, hello.id, hello.payload.as_slice()), (b'H', 0, HELLO));
        mux
    }

    fn send(&mut self, kind: u8, id: u32, payload: &[u8]) {
        self.stdin.as_mut().unwrap().write_all(&encode(kind, id, payload)).unwrap();
    }

    fn start(&mut self, id: u32, start: &Start) {
        self.send(b'S', id, &start.encode());
    }

    /// The next frame for stream `id`.
    fn next(&mut self, id: u32) -> Option<Frame> {
        if let Some(at) = self.held.iter().position(|f| f.id == id) {
            return Some(self.held.remove(at));
        }
        let until = Instant::now() + WAIT;
        loop {
            let frame = self.frames.recv_timeout(until.checked_duration_since(Instant::now())?).ok()?;
            if frame.id == id {
                return Some(frame);
            }
            self.held.push(frame);
        }
    }

    /// What stream `id` says until it ends.
    fn heard(&mut self, id: u32) -> Heard {
        let mut heard = Heard::default();
        while let Some(frame) = self.next(id) {
            match frame.kind {
                b'O' => heard.out.push_str(&String::from_utf8_lossy(&frame.payload)),
                b'E' => heard.err.push_str(&String::from_utf8_lossy(&frame.payload)),
                b'A' => heard.acked += status(&frame.payload) as u64,
                b'X' => return Heard { end: End::Exit(status(&frame.payload)), ..heard },
                b'F' => return Heard { end: End::Failed(String::from_utf8_lossy(&frame.payload).into()), ..heard },
                other => panic!("{} on stream {id}", other as char),
            }
        }
        heard
    }

    /// Output on stream `id` until it holds `text`.
    fn until(&mut self, id: u32, text: &str) -> String {
        let mut out = String::new();
        while !out.contains(text) {
            let frame = self.next(id).unwrap_or_else(|| panic!("no {text:?} in {out:?}"));
            assert_eq!(frame.kind, b'O', "{out:?}");
            out.push_str(&String::from_utf8_lossy(&frame.payload));
        }
        out
    }

    /// Whether the process ends within `WAIT`.
    fn ends(&mut self) -> bool {
        let until = Instant::now() + WAIT;
        while Instant::now() < until {
            if self.child.try_wait().unwrap().is_some() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    fn largest_frame(&self) -> usize {
        self.largest.try_iter().last().unwrap_or_default()
    }
}

impl Drop for Mux {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Debug, Default, PartialEq)]
struct Heard {
    out: String,
    err: String,
    acked: u64,
    end: End,
}

#[derive(Debug, Default, PartialEq)]
enum End {
    /// Nothing ended it within `WAIT`.
    #[default]
    Silent,
    Exit(i32),
    Failed(String),
}

/// Runs a scenario on the multiplexer, and on Perl's where there is one, and returns what the
/// multiplexer heard once the two agree.
fn both<T: PartialEq + Debug>(scenario: impl Fn(&mut Mux) -> T) -> T {
    let ours = scenario(&mut Mux::ours());
    if let Some(mut perl) = Mux::perl() {
        assert_eq!(scenario(&mut perl), ours, "the Perl multiplexer heard otherwise");
    }
    ours
}

fn command(argv: &[&str]) -> Start {
    Start { argv: argv.iter().map(|a| a.as_bytes().to_vec()).collect(), ..Start::default() }
}

fn sh(script: &str) -> Start {
    command(&["/bin/sh", "-c", script])
}

fn heard(out: &str, err: &str, acked: u64, end: End) -> Heard {
    Heard { out: out.into(), err: err.into(), acked, end }
}

/// Whether a process is gone: no longer there, or a zombie nothing has collected yet.
fn gone(pid: &str) -> bool {
    let until = Instant::now() + WAIT;
    while Instant::now() < until {
        match std::fs::read_to_string(format!("/proc/{}/stat", pid.trim())) {
            Err(_) => return true,
            Ok(stat) if stat.rsplit_once(") ").is_some_and(|(_, rest)| rest.starts_with('Z')) => return true,
            Ok(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
    false
}

#[test]
fn a_command_on_pipes_says_its_output_its_errors_and_how_it_ended() {
    let said = both(|m| {
        m.start(1, &sh("echo out; echo err >&2; exit 3"));
        m.heard(1)
    });
    assert_eq!(said, heard("out\n", "err\n", 0, End::Exit(3)));
}

#[test]
fn input_reaches_the_program_and_each_write_is_counted() {
    let said = both(|m| {
        m.start(1, &Start { stdin: true, ..command(&["cat"]) });
        m.send(b'I', 1, b"hello\n");
        m.send(b'C', 1, b"");
        m.heard(1)
    });
    assert_eq!(said, heard("hello\n", "", 6, End::Exit(0)));
}

#[test]
fn a_command_starts_in_its_folder_with_its_variables_over_the_multiplexers() {
    let said = both(|m| {
        let mut start = sh("pwd; echo \"$A\"; echo \"${NOT_SET-unset}\"");
        start.cwd = b"/tmp".to_vec();
        start.env = vec![b"A=b=c".to_vec(), b"NOT_SET".to_vec()];
        m.start(1, &start);
        m.heard(1)
    });
    assert_eq!(said, heard("/tmp\nb=c\nunset\n", "", 0, End::Exit(0)), "a value may hold =, and a pair without one sets nothing");
}

#[test]
fn a_terminal_has_its_size_and_is_the_commands_own() {
    let said = both(|m| {
        m.start(1, &Start { terminal: Some((100, 40)), ..sh("stty size; (: < /dev/tty) && echo controlling") });
        m.heard(1)
    });
    assert_eq!(said, heard("40 100\r\ncontrolling\r\n", "", 0, End::Exit(0)));
}

#[test]
fn a_terminal_takes_a_new_size_and_ctrl_d_ends_its_input() {
    let said = both(|m| {
        m.start(1, &Start { terminal: Some((80, 24)), ..sh("read line; stty size; cat") });
        m.send(b'R', 1, &[0, 132, 0, 50]);
        m.send(b'I', 1, b"\nhi\n");
        m.send(b'C', 1, b"");
        m.heard(1)
    });
    assert_eq!(said.end, End::Exit(0));
    // The terminal echoes the input as it's typed, before the program answers it.
    assert!(said.out.contains("50 132\r\n") && said.out.ends_with("50 132\r\nhi\r\n"), "{:?}", said.out);
}

#[test]
fn a_signal_reaches_the_commands_whole_group() {
    let (said, child) = both(|m| {
        m.start(1, &sh("sleep 30 & echo $!; wait"));
        let child = m.until(1, "\n");
        m.send(b'K', 1, &[]);
        (m.heard(1), gone(&child))
    });
    assert_eq!((said.end, child), (End::Exit(143), true), "SIGTERM unless the frame names another, to the shell and what it started");
    let killed = both(|m| {
        m.start(1, &sh("echo ready; sleep 30"));
        m.until(1, "ready");
        m.send(b'K', 1, &[9]);
        m.heard(1).end
    });
    assert_eq!(killed, End::Exit(137));
}

#[test]
fn a_command_that_cant_start_says_why() {
    let said = both(|m| {
        m.start(1, &command(&["/nonexistent/quayside-test"]));
        m.start(2, &Start { cwd: b"/nonexistent-quayside-folder".to_vec(), ..command(&["true"]) });
        m.start(3, &command(&[]));
        m.send(b'S', 4, &[1, 2, 3]);
        [m.heard(1), m.heard(2), m.heard(3), m.heard(4)]
    });
    assert_eq!(said[0], heard("", "/nonexistent/quayside-test: No such file or directory\n", 0, End::Exit(127)));
    assert_eq!(said[1], heard("", "/nonexistent-quayside-folder: No such file or directory\n", 0, End::Exit(126)));
    assert_eq!(said[2].end, End::Failed("no command".into()));
    assert_eq!(said[3].end, End::Failed("no command".into()), "a frame cut short");
}

#[test]
fn a_connection_to_a_port_carries_both_ways_until_either_side_closes_it() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let refused = both(|m| {
        m.send(b'T', 1, &port.to_be_bytes());
        m.heard(1)
    });
    assert_eq!(refused.end, End::Failed(format!("nothing answers on port {port}: Connection refused")));

    let said = both(|m| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut got = [0u8; 5];
            conn.read_exact(&mut got).unwrap();
            conn.write_all(b"pong\n").unwrap();
            got
        });
        m.send(b'T', 1, &port.to_be_bytes());
        m.send(b'I', 1, b"ping\n");
        let said = m.heard(1);
        (said, server.join().unwrap())
    });
    assert_eq!(said, (heard("pong\n", "", 5, End::Exit(0)), *b"ping\n"));

    let closed = both(|m| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut rest = Vec::new();
            conn.read_to_end(&mut rest).unwrap();
            rest
        });
        m.send(b'T', 1, &port.to_be_bytes());
        m.send(b'I', 1, b"bye");
        m.send(b'C', 1, b"");
        let rest = server.join().unwrap();
        m.send(b'K', 1, &[]);
        (m.heard(1), rest)
    });
    assert_eq!(closed, (heard("", "", 3, End::Exit(0)), b"bye".to_vec()), "closing input ends the connection's sending side");
}

#[test]
fn something_a_command_leaves_running_holds_its_output_for_two_seconds_at_most() {
    let said = both(|m| {
        let started = Instant::now();
        m.start(1, &sh("sleep 5 & echo started"));
        let said = m.heard(1);
        (said, (900..4500).contains(&started.elapsed().as_millis()))
    });
    assert_eq!(said, (heard("started\n", "", 0, End::Exit(0)), true));
}

#[test]
fn a_second_start_on_a_running_stream_is_ignored() {
    let said = both(|m| {
        let mut frames = encode(b'S', 1, &sh("echo one").encode());
        frames.extend(encode(b'S', 1, &sh("echo two").encode()));
        m.stdin.as_mut().unwrap().write_all(&frames).unwrap();
        m.heard(1)
    });
    assert_eq!(said, heard("one\n", "", 0, End::Exit(0)));
}

#[test]
fn long_output_comes_in_frames_quayside_takes() {
    let said = both(|m| {
        m.start(1, &sh("head -c 300000 /dev/zero | tr '\\0' x"));
        let said = m.heard(1);
        (said.out.len(), said.end, m.largest_frame() <= MAX_PAYLOAD)
    });
    assert_eq!(said, (300_000, End::Exit(0), true));
}

#[test]
fn quitting_or_losing_quayside_ends_every_command() {
    let quit = both(|m| {
        m.start(1, &sh("echo $$; exec sleep 30"));
        let pid = m.until(1, "\n");
        m.send(b'Q', 0, &[]);
        (m.ends(), gone(&pid))
    });
    assert_eq!(quit, (true, true));
    let lost = both(|m| {
        m.start(1, &sh("echo $$; exec sleep 30"));
        let pid = m.until(1, "\n");
        m.stdin = None;
        (m.ends(), gone(&pid))
    });
    assert_eq!(lost, (true, true));
}
