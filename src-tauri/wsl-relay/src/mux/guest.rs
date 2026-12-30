//! The multiplexer as it runs in a microVM sandbox: one thread and a poll(2) loop that reads
//! Quayside's frames on standard input, starts each command on a pseudo-terminal or on pipes in a
//! session of its own, connects to ports on 127.0.0.1, and writes what they say back as frames on
//! standard output. It does what Quayside's Perl multiplexer did before it (`tests/mux.pl`, which
//! the tests run beside it), frame for frame, without Perl, and while nothing happens it waits in
//! poll for a frame or a command's exit rather than waking twice a second.

use std::{
    collections::BTreeMap,
    ffi::{CStr, CString},
    io,
    net::TcpStream,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    rc::Rc,
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};

use super::{HELLO, Reader, Start, push};

/// The most of a stream's output one frame carries.
const OUTPUT: usize = 64 << 10;
/// The most of Quayside's frames read at once.
const INPUT: usize = 256 << 10;
/// The largest frame the multiplexer takes; a longer one means the stream is lost.
const LIMIT: usize = 16 << 20;
/// How long a command that exited may keep its output open, through something it left running,
/// before the multiplexer reads what's there and says it ended.
const GRACE: Duration = Duration::from_secs(2);

/// The pipe the SIGCHLD handler writes to, so poll wakes when a command exits.
static WAKE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn child_exited(_: libc::c_int) {
    // SAFETY: errno is this thread's and is put back as it was; write(2) is async-signal-safe and
    // the byte it writes is on this handler's stack.
    unsafe {
        let errno = *libc::__errno_location();
        let fd = WAKE.load(Ordering::Relaxed);
        if fd >= 0 {
            libc::write(fd, [1u8].as_ptr().cast(), 1);
        }
        *libc::__errno_location() = errno;
    }
}

/// One command, or one connection to a port.
struct Stream {
    /// The command's process, which leads a session and process group of its own; 0 for a
    /// connection.
    pid: libc::pid_t,
    terminal: bool,
    /// Where its input goes until that's closed: a pipe, the terminal, or the connection. A
    /// terminal's and a connection's are their output too.
    input: Option<Rc<OwnedFd>>,
    out: Option<Rc<OwnedFd>>,
    err: Option<Rc<OwnedFd>>,
    /// Input the program hasn't taken yet.
    pending: Vec<u8>,
    /// Close the input once what's pending is written.
    close: bool,
    /// How it ended, and when.
    status: Option<i32>,
    ended: Option<Instant>,
}

impl Stream {
    fn new(pid: libc::pid_t, terminal: bool, input: Option<Rc<OwnedFd>>, out: Rc<OwnedFd>, err: Option<Rc<OwnedFd>>) -> Stream {
        Stream { pid, terminal, input, out: Some(out), err, pending: Vec::new(), close: false, status: None, ended: None }
    }

    fn connection(&self) -> bool {
        self.pid == 0
    }

    fn fd(&self, which: Which) -> Option<RawFd> {
        match which {
            Which::Out => self.out.as_ref(),
            Which::Err => self.err.as_ref(),
            Which::In => self.input.as_ref(),
        }
        .map(|fd| fd.as_raw_fd())
    }

    /// Closes its input: a connection says it's done writing, a pipe closes, and a terminal's
    /// stays open for its output.
    fn drop_input(&mut self) {
        if let (true, Some(fd)) = (self.connection(), &self.input) {
            // SAFETY: shutdown(2) on a socket this stream owns.
            unsafe { libc::shutdown(fd.as_raw_fd(), libc::SHUT_WR) };
        }
        self.input = None;
        self.pending.clear();
    }

    /// Its output reached its end: a connection has closed, a terminal's program has gone, or one
    /// of a command's pipes is done.
    fn gone(&mut self, which: Which) {
        if self.connection() {
            (self.out, self.input) = (None, None);
            self.pending.clear();
            (self.status, self.ended) = (Some(0), Some(Instant::now()));
        } else if self.terminal {
            (self.out, self.input) = (None, None);
            self.pending.clear();
        } else if which == Which::Out {
            self.out = None;
        } else {
            self.err = None;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Out,
    Err,
    In,
}

struct Mux {
    streams: BTreeMap<u32, Stream>,
    /// Frames waiting to go to standard output, written before the multiplexer next waits.
    out: Vec<u8>,
    buf: Vec<u8>,
}

/// Runs the multiplexer on standard input and output until Quayside quits it or goes away.
pub fn run() -> i32 {
    let wake = match pipe(libc::O_NONBLOCK) {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("quayside-wsl-relay mux: {}", said(&e));
            return 1;
        }
    };
    WAKE.store(wake.1.as_raw_fd(), Ordering::Relaxed);
    // SAFETY: the handler only writes a byte to the wake pipe, and the structure is zeroed and
    // then filled as sigaction(2) asks.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = child_exited as extern "C" fn(libc::c_int) as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART | libc::SA_NOCLDSTOP;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut());
    }
    let mut mux = Mux { streams: BTreeMap::new(), out: Vec::new(), buf: vec![0; OUTPUT] };
    push(&mut mux.out, b'H', 0, HELLO);
    let mut reader = Reader::new(LIMIT);
    let mut input = vec![0u8; INPUT];
    loop {
        let mut fds = vec![poll_for(0, libc::POLLIN), poll_for(wake.0.as_raw_fd(), libc::POLLIN)];
        let mut watched = Vec::new();
        for (&id, s) in &mux.streams {
            for (which, events) in [(Which::Out, libc::POLLIN), (Which::Err, libc::POLLIN), (Which::In, libc::POLLOUT)] {
                if let Some(fd) = s.fd(which).filter(|_| which != Which::In || !s.pending.is_empty()) {
                    fds.push(poll_for(fd, events));
                    watched.push((id, which, fd));
                }
            }
        }
        mux.flush();
        // SAFETY: `fds` is a live array of `fds.len()` pollfd structures.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, mux.wait_ms()) };
        if ready > 0 {
            if fds[0].revents != 0 {
                // SAFETY: reads into a buffer of `INPUT` bytes this function owns.
                let n = unsafe { libc::read(0, input.as_mut_ptr().cast(), INPUT) };
                if n == 0 || (n < 0 && !interrupted()) {
                    mux.quit();
                }
                if n > 0 {
                    let Ok(frames) = reader.push(&input[..n as usize]) else { mux.quit() };
                    for frame in frames {
                        if frame.kind == b'Q' {
                            mux.quit();
                        }
                        mux.handle(frame.kind, frame.id, &frame.payload);
                    }
                }
            }
            for (at, &(id, which, fd)) in watched.iter().enumerate() {
                // A frame may have closed this stream's end since poll answered for it.
                if fds[at + 2].revents == 0 || mux.streams.get(&id).and_then(|s| s.fd(which)) != Some(fd) {
                    continue;
                }
                match which {
                    Which::In => mux.write_to(id),
                    out => mux.read_from(id, out, false),
                }
            }
            if fds[1].revents != 0 {
                // SAFETY: empties the wake pipe into a buffer of `OUTPUT` bytes this mux owns.
                while unsafe { libc::read(wake.0.as_raw_fd(), mux.buf.as_mut_ptr().cast(), OUTPUT) } > 0 {}
            }
        }
        mux.reap();
        mux.finish();
    }
}

impl Mux {
    fn frame(&mut self, kind: u8, id: u32, payload: &[u8]) {
        push(&mut self.out, kind, id, payload);
    }

    /// Writes the frames that are waiting. Standard output is Quayside, so when it's gone, so is
    /// the multiplexer.
    fn flush(&mut self) {
        let mut at = 0;
        while at < self.out.len() {
            // SAFETY: writes from the frames this mux owns.
            let n = unsafe { libc::write(1, self.out[at..].as_ptr().cast(), self.out.len() - at) };
            if n > 0 {
                at += n as usize;
            } else if !(n < 0 && interrupted()) {
                // SAFETY: ends the process without running anything else.
                unsafe { libc::_exit(0) };
            }
        }
        self.out.clear();
    }

    /// How long poll may wait: until a command that exited has had its grace, or for as long as
    /// it takes something to happen.
    fn wait_ms(&self) -> libc::c_int {
        let left = self
            .streams
            .values()
            .filter(|s| s.status.is_some() && !s.terminal && (s.out.is_some() || s.err.is_some()))
            .filter_map(|s| s.ended.map(|ended| GRACE.saturating_sub(ended.elapsed())))
            .min();
        left.map_or(-1, |left| left.as_millis().min(GRACE.as_millis()) as libc::c_int + 1)
    }

    fn handle(&mut self, kind: u8, id: u32, p: &[u8]) {
        if !self.streams.contains_key(&id) {
            match kind {
                b'S' => self.start(id, p),
                b'T' => self.connect(id, p),
                _ => {}
            }
            return;
        }
        let Some(s) = self.streams.get_mut(&id) else { return };
        match kind {
            b'I' if s.input.is_some() => s.pending.extend_from_slice(p),
            // A terminal's end of input is ^D; a pipe or a connection closes once its input is written.
            b'C' if s.terminal => {
                if s.input.is_some() {
                    s.pending.push(4);
                }
            }
            b'C' if s.pending.is_empty() => s.drop_input(),
            b'C' => s.close = true,
            b'R' if s.terminal => {
                if let (Some(fd), [c0, c1, r0, r1, ..]) = (&s.out, p) {
                    set_size(fd.as_raw_fd(), u16::from_be_bytes([*c0, *c1]), u16::from_be_bytes([*r0, *r1]));
                }
            }
            b'K' if s.connection() => s.gone(Which::Out),
            b'K' => {
                let signal = p.first().copied().filter(|&n| n != 0).unwrap_or(15);
                // SAFETY: kill(2) on the process group of a command this mux started.
                unsafe { libc::kill(-s.pid, libc::c_int::from(signal)) };
            }
            _ => {}
        }
    }

    fn fail(&mut self, id: u32, why: &str) {
        self.frame(b'F', id, why.as_bytes());
    }

    fn start(&mut self, id: u32, p: &[u8]) {
        let Some(start) = Start::decode(p).filter(|s| !s.argv.is_empty()) else { return self.fail(id, "no command") };
        let Some(command) = Command::new(&start) else { return self.fail(id, "a command can't hold a NUL character") };
        let stream = match start.terminal {
            Some((cols, rows)) => on_terminal(&command, cols, rows),
            None => on_pipes(&command, start.stdin),
        };
        match stream {
            Ok(stream) => {
                self.streams.insert(id, stream);
            }
            Err(why) => self.fail(id, &why),
        }
    }

    fn connect(&mut self, id: u32, p: &[u8]) {
        let port = p.get(..2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]));
        let socket = match port {
            0 => Err(io::Error::from_raw_os_error(libc::EINVAL)),
            port => TcpStream::connect(("127.0.0.1", port)),
        };
        match socket.and_then(|s| s.set_nonblocking(true).map(|_| s)) {
            Ok(socket) => {
                let fd = Rc::new(OwnedFd::from(socket));
                self.streams.insert(id, Stream::new(0, false, Some(fd.clone()), fd, None));
            }
            Err(e) => self.fail(id, &format!("nothing answers on port {port}: {}", said(&e))),
        }
    }

    /// Reads what one of a stream's outputs has now, or all it has when `drain`ing; its end
    /// closes it.
    fn read_from(&mut self, id: u32, which: Which, drain: bool) {
        let kind = if which == Which::Err { b'E' } else { b'O' };
        while let Some(fd) = self.streams.get(&id).and_then(|s| s.fd(which)) {
            // SAFETY: reads into a buffer of `OUTPUT` bytes this mux owns.
            let n = unsafe { libc::read(fd, self.buf.as_mut_ptr().cast(), OUTPUT) };
            if n > 0 {
                push(&mut self.out, kind, id, &self.buf[..n as usize]);
                if drain {
                    continue;
                }
                return;
            }
            if n < 0 && interrupted() {
                return;
            }
            if let Some(s) = self.streams.get_mut(&id) {
                s.gone(which);
            }
            return;
        }
    }

    /// Writes what a stream's program can take of its pending input, and says how much.
    fn write_to(&mut self, id: u32) {
        let Some(s) = self.streams.get_mut(&id) else { return };
        let Some(fd) = s.fd(Which::In) else { return };
        // SAFETY: writes from the input this stream holds.
        let n = unsafe { libc::write(fd, s.pending.as_ptr().cast(), s.pending.len()) };
        if n >= 0 {
            s.pending.drain(..n as usize);
            push(&mut self.out, b'A', id, &(n as u32).to_be_bytes());
            if s.close && s.pending.is_empty() {
                s.drop_input();
            }
        } else if !interrupted() {
            s.drop_input();
        }
    }

    /// Collects every command that exited.
    fn reap(&mut self) {
        loop {
            let mut status = 0;
            // SAFETY: waitpid(2) with a status this function owns.
            let pid = unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) };
            if pid <= 0 {
                return;
            }
            let code = if libc::WIFSIGNALED(status) { 128 + libc::WTERMSIG(status) } else { libc::WEXITSTATUS(status) };
            for s in self.streams.values_mut().filter(|s| s.pid == pid) {
                (s.status, s.ended) = (Some(code), Some(Instant::now()));
            }
        }
    }

    /// Says how each stream that ended did, once what it wrote has been read. A command's pipes
    /// stay open while something it left running holds them, for `GRACE` at most.
    fn finish(&mut self) {
        let done: Vec<u32> = self
            .streams
            .iter()
            .filter(|(_, s)| s.status.is_some())
            .filter(|(_, s)| s.terminal || (s.out.is_none() && s.err.is_none()) || s.ended.is_some_and(|ended| ended.elapsed() >= GRACE))
            .map(|(id, _)| *id)
            .collect();
        for id in done {
            for which in [Which::Out, Which::Err] {
                self.read_from(id, which, true);
                if let Some(s) = self.streams.get_mut(&id).filter(|s| s.fd(which).is_some()) {
                    s.gone(which);
                }
            }
            let Some(mut s) = self.streams.remove(&id) else { continue };
            s.drop_input();
            self.frame(b'X', id, &s.status.unwrap_or_default().to_be_bytes());
        }
    }

    /// Ends every command, and the multiplexer.
    fn quit(&mut self) -> ! {
        for s in self.streams.values().filter(|s| !s.connection()) {
            // SAFETY: kill(2) on the process group of a command this mux started.
            unsafe { libc::kill(-s.pid, libc::SIGKILL) };
        }
        self.flush();
        // SAFETY: ends the process without running anything else.
        unsafe { libc::_exit(0) }
    }
}

/// A command ready to run in a child: everything it needs made before the fork.
struct Command {
    argv: Vec<CString>,
    env: Vec<(CString, CString)>,
    cwd: Option<CString>,
}

impl Command {
    fn new(start: &Start) -> Option<Command> {
        let text = |bytes: &[u8]| CString::new(bytes).ok();
        let argv = start.argv.iter().map(|a| text(a)).collect::<Option<Vec<_>>>()?;
        let mut env = Vec::new();
        for pair in &start.env {
            // A pair without `=` sets nothing.
            if let Some(eq) = pair.iter().position(|&b| b == b'=') {
                env.push((text(&pair[..eq])?, text(&pair[eq + 1..])?));
            }
        }
        let cwd = if start.cwd.is_empty() { None } else { Some(text(&start.cwd)?) };
        Some(Command { argv, env, cwd })
    }

    /// In the child: its environment and folder, then the program. Never returns: a folder it
    /// can't enter ends it with 126, and a program it can't run with 127, each saying why on its
    /// standard error as the Perl multiplexer did.
    ///
    /// # Safety
    ///
    /// Called only in a child of `fork`, with its standard input, output and error in place. The
    /// multiplexer runs one thread, so the child may use anything it could.
    unsafe fn exec(&self) -> ! {
        // SAFETY: as this function's contract says; each pointer is to a string this command owns.
        unsafe {
            for (key, value) in &self.env {
                libc::setenv(key.as_ptr(), value.as_ptr(), 1);
            }
            if let Some(cwd) = &self.cwd
                && libc::chdir(cwd.as_ptr()) != 0
            {
                died(cwd.to_bytes(), 126);
            }
            libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            libc::signal(libc::SIGCHLD, libc::SIG_DFL);
            let mut argv: Vec<*const libc::c_char> = self.argv.iter().map(|a| a.as_ptr()).collect();
            argv.push(std::ptr::null());
            libc::execvp(argv[0], argv.as_ptr());
            died(self.argv[0].to_bytes(), 127)
        }
    }
}

/// In a child: `<what>: <why>` on standard error, in one write, then the end with `status`.
fn died(what: &[u8], status: libc::c_int) -> ! {
    // SAFETY: strerror(3) of this thread's errno, read before anything else changes it, and
    // write(2) from a buffer on this stack.
    unsafe {
        let why = CStr::from_ptr(libc::strerror(*libc::__errno_location())).to_bytes();
        let mut line = [0u8; 4096];
        let mut len = 0;
        for part in [what, b": ", why, b"\n"] {
            let n = part.len().min(line.len() - len);
            line[len..len + n].copy_from_slice(&part[..n]);
            len += n;
        }
        libc::write(2, line.as_ptr().cast(), len);
        libc::_exit(status)
    }
}

/// Starts a command on a pseudo-terminal of its own, which is its controlling terminal.
fn on_terminal(command: &Command, cols: u16, rows: u16) -> Result<Stream, String> {
    let no_terminal = |e: io::Error| format!("no terminal: {}", said(&e));
    let master = open(c"/dev/ptmx", libc::O_RDWR | libc::O_NOCTTY).map_err(no_terminal)?;
    let unlock: libc::c_int = 0;
    let mut number: libc::c_uint = 0;
    // SAFETY: TIOCSPTLCK reads an int and TIOCGPTN writes an unsigned int, each this function's own.
    let opened = unsafe {
        libc::ioctl(master.as_raw_fd(), libc::TIOCSPTLCK, &unlock as *const libc::c_int) == 0
            && libc::ioctl(master.as_raw_fd(), libc::TIOCGPTN, &mut number as *mut libc::c_uint) == 0
    };
    if !opened {
        return Err(no_terminal(io::Error::last_os_error()));
    }
    let Ok(slave) = CString::new(format!("/dev/pts/{number}")) else { return Err("no terminal: no name for it".into()) };
    set_size(master.as_raw_fd(), cols, rows);
    let pid = fork().map_err(|e| format!("fork: {}", said(&e)))?;
    if pid == 0 {
        // SAFETY: in the child, which has its own copy of every descriptor: a session of its own,
        // the terminal as its controlling one and as its standard input, output and error, then
        // the command.
        unsafe {
            libc::setsid();
            let fd = libc::open(slave.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
            if fd < 0 {
                libc::_exit(127);
            }
            libc::ioctl(fd, libc::TIOCSCTTY, 0);
            for target in 0..3 {
                libc::dup2(fd, target);
            }
            command.exec()
        }
    }
    nonblocking(master.as_raw_fd());
    let master = Rc::new(master);
    Ok(Stream::new(pid, true, Some(master.clone()), master, None))
}

/// Starts a command on pipes: its output and errors apart, and its input open only when it reads.
fn on_pipes(command: &Command, stdin: bool) -> Result<Stream, String> {
    let piped = |e: io::Error| format!("pipe: {}", said(&e));
    let (in_read, in_write) = pipe(0).map_err(piped)?;
    let (out_read, out_write) = pipe(0).map_err(piped)?;
    let (err_read, err_write) = pipe(0).map_err(piped)?;
    let null = if stdin { None } else { Some(open(c"/dev/null", libc::O_RDONLY).map_err(piped)?) };
    let pid = fork().map_err(|e| format!("fork: {}", said(&e)))?;
    if pid == 0 {
        // SAFETY: in the child, which has its own copy of every descriptor: a session of its own,
        // then the pipes as its standard input, output and error, then the command.
        unsafe {
            libc::setsid();
            libc::dup2(null.as_ref().unwrap_or(&in_read).as_raw_fd(), 0);
            libc::dup2(out_write.as_raw_fd(), 1);
            libc::dup2(err_write.as_raw_fd(), 2);
            command.exec()
        }
    }
    drop((in_read, out_write, err_write, null));
    let input = stdin.then(|| {
        nonblocking(in_write.as_raw_fd());
        Rc::new(in_write)
    });
    nonblocking(out_read.as_raw_fd());
    nonblocking(err_read.as_raw_fd());
    Ok(Stream::new(pid, false, input, Rc::new(out_read), Some(Rc::new(err_read))))
}

fn fork() -> io::Result<libc::pid_t> {
    // SAFETY: the multiplexer runs one thread, so the child is a whole copy of it.
    match unsafe { libc::fork() } {
        -1 => Err(io::Error::last_os_error()),
        pid => Ok(pid),
    }
}

/// A pipe whose ends close when a program starts, with `flags` too.
fn pipe(flags: libc::c_int) -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: pipe2(2) fills the two descriptors, which are this function's to own from then on.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: as above.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn open(path: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: open(2) on a NUL-terminated path; the descriptor it returns is this function's.
    match unsafe { libc::open(path.as_ptr(), flags | libc::O_CLOEXEC) } {
        -1 => Err(io::Error::last_os_error()),
        // SAFETY: as above.
        fd => Ok(unsafe { OwnedFd::from_raw_fd(fd) }),
    }
}

fn nonblocking(fd: RawFd) {
    // SAFETY: fcntl(2) on a descriptor the caller owns.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
    }
}

fn set_size(fd: RawFd, cols: u16, rows: u16) {
    let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: TIOCSWINSZ reads the winsize this function owns.
    unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &size as *const libc::winsize) };
}

fn poll_for(fd: RawFd, events: libc::c_short) -> libc::pollfd {
    libc::pollfd { fd, events, revents: 0 }
}

/// Whether the last call would have waited, or a signal broke into it: neither ends anything.
fn interrupted() -> bool {
    matches!(io::Error::last_os_error().raw_os_error(), Some(libc::EAGAIN | libc::EINTR))
}

/// What an error says, as strerror(3) words it, without Rust's "(os error N)".
fn said(e: &io::Error) -> String {
    let text = e.to_string();
    match text.rsplit_once(" (os error ") {
        Some((words, _)) => words.to_string(),
        None => text,
    }
}
