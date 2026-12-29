//! Printing in the terminal: text and tables for people, JSON for scripts. State is a lamp, a
//! shape and a word, as in the app; the shape and color only show on a terminal, and color only
//! when the terminal wants it (`NO_COLOR` turns it off).

use std::io::{IsTerminal, Write};

use serde_json::Value;

use super::Failure;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// Running, answering, in use.
    Run,
    /// Healthy, passed, on.
    Ok,
    /// Starting, restarting, waiting.
    Busy,
    Warn,
    Bad,
    /// Stopped, off, missing.
    Off,
    Info,
}

impl Tone {
    fn shape(self) -> &'static str {
        match self {
            Tone::Run => "●",
            Tone::Ok => "✓",
            Tone::Busy => "◐",
            Tone::Warn => "▲",
            Tone::Bad => "✗",
            Tone::Off => "○",
            Tone::Info => "i",
        }
    }

    fn color(self) -> &'static str {
        match self {
            Tone::Run | Tone::Ok => "32",
            Tone::Busy | Tone::Warn => "33",
            Tone::Bad => "31",
            Tone::Off => "90",
            Tone::Info => "36",
        }
    }
}

/// One cell of a table: text, and a lamp tone when the cell is a state.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub text: String,
    pub tone: Option<Tone>,
}

impl Cell {
    pub fn lamp(tone: Tone, word: impl Into<String>) -> Cell {
        Cell { text: word.into(), tone: Some(tone) }
    }
}

impl From<String> for Cell {
    fn from(text: String) -> Cell {
        Cell { text, tone: None }
    }
}

impl From<&str> for Cell {
    fn from(text: &str) -> Cell {
        Cell { text: text.to_string(), tone: None }
    }
}

pub struct Out {
    stdout: Box<dyn Write + Send>,
    stderr: Box<dyn Write + Send>,
    /// Standard output is a terminal: lamps get their shapes and tables fit its width.
    pub tty: bool,
    /// Standard error is a terminal, so progress is worth showing there.
    pub err_tty: bool,
    color: bool,
    err_color: bool,
    width: usize,
    /// How long the progress line on standard error is, so the next one covers it.
    progress: usize,
}

fn colorable() -> bool {
    std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()) && std::env::var("TERM").map_or(true, |t| t != "dumb")
}

fn chars(text: &str) -> usize {
    text.chars().count()
}

/// JSON with everything outside ASCII escaped, so it reads the same through any console's code page.
fn ascii(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// Writes a line; a reader that went away (`quayside ps | head -1`) ends the program quietly.
fn put(writer: &mut dyn Write, text: &str, newline: bool) {
    let result = if newline { writeln!(writer, "{text}") } else { write!(writer, "{text}").and_then(|()| writer.flush()) };
    if result.is_err_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe) {
        std::process::exit(super::exit::OK);
    }
}

impl Out {
    pub fn real() -> Out {
        let tty = std::io::stdout().is_terminal();
        let err_tty = std::io::stderr().is_terminal();
        Out {
            stdout: Box::new(std::io::stdout()),
            stderr: Box::new(std::io::stderr()),
            tty,
            err_tty,
            color: tty && colorable() && vt(false),
            err_color: err_tty && colorable() && vt(true),
            width: if tty { terminal_width() } else { 0 },
            progress: 0,
        }
    }

    /// Output kept in memory, as a pipe would get it, for tests.
    #[cfg(test)]
    pub fn memory() -> (Out, Captured, Captured) {
        let (stdout, stderr) = (Captured::default(), Captured::default());
        let out = Out {
            stdout: Box::new(stdout.clone()),
            stderr: Box::new(stderr.clone()),
            tty: false,
            err_tty: false,
            color: false,
            err_color: false,
            width: 0,
            progress: 0,
        };
        (out, stdout, stderr)
    }

    /// As a terminal sees it: lamps, tables fitted to `width` columns, no color.
    #[cfg(test)]
    pub fn terminal(width: usize) -> (Out, Captured, Captured) {
        let (mut out, stdout, stderr) = Self::memory();
        (out.tty, out.err_tty, out.width) = (true, true, width);
        (out, stdout, stderr)
    }

    /// A line on standard output.
    pub fn say(&mut self, text: impl AsRef<str>) {
        self.progress_done();
        let text = text.as_ref();
        put(&mut self.stdout, text.strip_suffix('\n').unwrap_or(text), true);
    }

    /// A line on standard error: progress, notes and hints, which never mix into what scripts read.
    pub fn tell(&mut self, text: impl AsRef<str>) {
        self.progress_done();
        put(&mut self.stderr, text.as_ref(), true);
    }

    /// A line of progress on standard error, such as how much of an export is written, which the
    /// next one replaces. Only a terminal shows it.
    pub fn progress(&mut self, text: &str) {
        if !self.err_tty {
            return;
        }
        let pad = self.progress.saturating_sub(chars(text));
        put(&mut self.stderr, &format!("\r{text}{}", " ".repeat(pad)), false);
        self.progress = chars(text);
    }

    /// Clears the progress line, if there is one.
    pub fn progress_done(&mut self) {
        if self.progress > 0 {
            let blank = " ".repeat(self.progress);
            put(&mut self.stderr, &format!("\r{blank}\r"), false);
            self.progress = 0;
        }
    }

    /// A question on standard error, with the answer typed on the same line.
    pub fn prompt(&mut self, text: &str) {
        self.progress_done();
        put(&mut self.stderr, text, false);
    }

    /// Output passed through as it came, such as a command's in a sandbox.
    pub fn raw(&mut self, text: &str, stderr: bool) {
        self.progress_done();
        put(if stderr { &mut self.stderr } else { &mut self.stdout }, text, false);
    }

    /// A value as JSON: indented for a person at a terminal, one line for a script.
    pub fn json(&mut self, value: &Value) {
        self.progress_done();
        let text = if self.tty { serde_json::to_string_pretty(value) } else { serde_json::to_string(value) }.unwrap_or_default();
        put(&mut self.stdout, &ascii(&text), true);
    }

    /// One value of a stream, as a line of JSON.
    pub fn json_line(&mut self, value: &Value) {
        self.progress_done();
        put(&mut self.stdout, &ascii(&serde_json::to_string(value).unwrap_or_default()), true);
    }

    pub fn failure(&mut self, failure: &Failure, json: bool) {
        self.progress_done();
        if json {
            put(&mut self.stderr, &ascii(&serde_json::to_string(&failure.to_json()).unwrap_or_default()), true);
            return;
        }
        let label = if self.err_color { "\x1b[31mError:\x1b[0m" } else { "Error:" };
        put(&mut self.stderr, &format!("{label} {}", failure.message), true);
        if let Some(detail) = failure.detail.as_deref().filter(|d| !d.trim().is_empty() && d.trim() != failure.message) {
            for line in detail.lines().take(12) {
                put(&mut self.stderr, &format!("  {line}"), true);
            }
        }
        if let Some(hint) = &failure.hint {
            put(&mut self.stderr, hint, true);
        }
    }

    /// A state as a lamp: its shape and word on a terminal, the word alone in a pipe.
    pub fn lamp(&self, tone: Tone, word: &str) -> String {
        match (self.tty, self.color) {
            (true, true) => format!("\x1b[{}m{}\x1b[0m {word}", tone.color(), tone.shape()),
            (true, false) => format!("{} {word}", tone.shape()),
            _ => word.to_string(),
        }
    }

    /// Text that matters less, dimmed when there's color.
    pub fn dim(&self, text: &str) -> String {
        if self.color { format!("\x1b[2m{text}\x1b[0m") } else { text.to_string() }
    }

    pub fn bold(&self, text: &str) -> String {
        if self.color { format!("\x1b[1m{text}\x1b[0m") } else { text.to_string() }
    }

    /// Rows in aligned columns under a header. On a terminal narrower than the table, the `flex`
    /// column gives up its room first, its values cut with an ellipsis.
    pub fn table(&mut self, head: &[&str], rows: &[Vec<Cell>], flex: Option<usize>) {
        self.progress_done();
        let text = |cell: &Cell| match cell.tone {
            Some(tone) if self.tty => format!("{} {}", tone.shape(), cell.text),
            _ => cell.text.clone(),
        };
        let cells: Vec<Vec<String>> = rows.iter().map(|row| row.iter().map(text).collect()).collect();
        let mut widths: Vec<usize> = head.iter().map(|h| chars(h)).collect();
        for row in &cells {
            for (i, cell) in row.iter().enumerate().take(widths.len()) {
                widths[i] = widths[i].max(chars(cell));
            }
        }
        if let Some(flex) = flex.filter(|&f| f < widths.len() && self.width > 0) {
            let total = widths.iter().sum::<usize>() + 2 * widths.len().saturating_sub(1);
            if total > self.width {
                widths[flex] = self.width.saturating_sub(total - widths[flex]).max(8);
            }
        }
        let last = widths.len().saturating_sub(1);
        let line = |cells: &[String], tones: &[Option<Tone>], color: bool| {
            let mut out = String::new();
            for (i, cell) in cells.iter().enumerate().take(widths.len()) {
                let fitted = fit(cell, widths[i]);
                let pad = if i == last { 0 } else { widths[i] - chars(&fitted) + 2 };
                match tones.get(i).copied().flatten() {
                    Some(tone) if color => {
                        // Only the shape takes the tone's color: the word stays readable.
                        let (shape, word) = fitted.split_once(' ').unwrap_or((&fitted, ""));
                        out.push_str(&format!("\x1b[{}m{shape}\x1b[0m {word}", tone.color()));
                    }
                    _ => out.push_str(&fitted),
                }
                out.push_str(&" ".repeat(pad));
            }
            out.trim_end().to_string()
        };
        let header: Vec<String> = head.iter().map(|h| h.to_string()).collect();
        let header = line(&header, &[], false);
        let header = self.dim(&header);
        put(&mut self.stdout, &header, true);
        for (row, cells) in rows.iter().zip(&cells) {
            let tones: Vec<Option<Tone>> = row.iter().map(|c| c.tone).collect();
            let text = line(cells, &tones, self.color && self.tty);
            put(&mut self.stdout, &text, true);
        }
    }
}

/// `text` cut to `width` characters with an ellipsis.
fn fit(text: &str, width: usize) -> String {
    if chars(text) <= width {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(width.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// Bytes written to memory, shared with the test reading them.
#[cfg(test)]
#[derive(Clone, Default)]
pub struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

#[cfg(test)]
impl Captured {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

#[cfg(test)]
impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
fn vt(stderr: bool) -> bool {
    use windows_sys::Win32::System::Console::{ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    let mut mode = 0;
    // SAFETY: plain Win32 calls on this process's own standard handle.
    unsafe {
        let handle = GetStdHandle(if stderr { STD_ERROR_HANDLE } else { STD_OUTPUT_HANDLE });
        // A terminal that isn't a console (mintty's pipes) reads escape codes itself.
        GetConsoleMode(handle, &mut mode) == 0 || mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0
    }
}

#[cfg(not(windows))]
fn vt(_stderr: bool) -> bool {
    true
}

#[cfg(windows)]
fn terminal_width() -> usize {
    use windows_sys::Win32::System::Console::{CONSOLE_SCREEN_BUFFER_INFO, GetConsoleScreenBufferInfo, GetStdHandle, STD_OUTPUT_HANDLE};
    // SAFETY: `info` is plain data the call fills in.
    unsafe {
        let mut info: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
        if GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) != 0 {
            return (info.srWindow.Right - info.srWindow.Left + 1).max(0) as usize;
        }
    }
    columns()
}

#[cfg(unix)]
fn terminal_width() -> usize {
    // SAFETY: TIOCGWINSZ fills in `size`, plain data, for standard output.
    unsafe {
        let mut size: libc::winsize = std::mem::zeroed();
        if libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) == 0 && size.ws_col > 0 {
            return size.ws_col as usize;
        }
    }
    columns()
}

fn columns() -> usize {
    std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(0)
}

/// On Windows, Quayside is a windowed program, so it has no console of its own. Run from a
/// terminal through `quayside.cmd`, it writes to the terminal's console (standard handles Windows
/// left out point there; ones the shell redirected, as with `> out.txt`, stay as they are) and turns
/// on escape codes for color, putting the console back as it was afterwards.
#[cfg(windows)]
pub struct Console {
    restore: Option<(windows_sys::Win32::Foundation::HANDLE, u32)>,
}

#[cfg(windows)]
impl Console {
    pub fn attach() -> Console {
        use windows_sys::Win32::{
            Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
            System::Console::{
                ATTACH_PARENT_PROCESS, AttachConsole, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
                STD_OUTPUT_HANDLE, SetConsoleMode, SetStdHandle,
            },
        };
        let ids = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE];
        // SAFETY: plain Win32 calls; the handles opened here stay open for the life of the process.
        unsafe {
            let missing = |id| {
                let handle = GetStdHandle(id);
                handle.is_null() || handle == INVALID_HANDLE_VALUE
            };
            if ids.iter().any(|&id| missing(id)) && AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
                for id in ids {
                    if missing(id) {
                        let name: Vec<u16> = if id == STD_INPUT_HANDLE { "CONIN$" } else { "CONOUT$" }.encode_utf16().chain(Some(0)).collect();
                        let handle = CreateFileW(
                            name.as_ptr(),
                            GENERIC_READ | GENERIC_WRITE,
                            FILE_SHARE_READ | FILE_SHARE_WRITE,
                            std::ptr::null(),
                            OPEN_EXISTING,
                            0,
                            std::ptr::null_mut(),
                        );
                        if handle != INVALID_HANDLE_VALUE {
                            SetStdHandle(id, handle);
                        }
                    }
                }
            }
            let out = GetStdHandle(STD_OUTPUT_HANDLE);
            let mut mode = 0;
            let restore = (GetConsoleMode(out, &mut mode) != 0
                && mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING == 0
                && SetConsoleMode(out, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0)
                .then_some((out, mode));
            Console { restore }
        }
    }
}

#[cfg(windows)]
impl Drop for Console {
    fn drop(&mut self) {
        if let Some((handle, mode)) = self.restore {
            // SAFETY: the console handle is still open; this puts back the mode it had.
            unsafe { windows_sys::Win32::System::Console::SetConsoleMode(handle, mode) };
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn json_is_ascii_whatever_the_names_hold() {
        let (mut out, stdout, _) = Out::memory();
        out.json(&json!({ "name": "café-🚢", "n": 1 }));
        assert_eq!(stdout.text(), "{\"name\":\"caf\\u00e9-\\ud83d\\udea2\",\"n\":1}\n");
        let back: Value = serde_json::from_str(&stdout.text()).unwrap();
        assert_eq!(back["name"], "café-🚢", "and reads back the same");
    }

    #[test]
    fn lamps_are_a_word_in_a_pipe_and_a_shape_and_word_on_a_terminal() {
        let (piped, _, _) = Out::memory();
        assert_eq!(piped.lamp(Tone::Run, "running"), "running");
        let (terminal, _, _) = Out::terminal(80);
        assert_eq!(terminal.lamp(Tone::Run, "running"), "● running");
        assert_eq!(terminal.lamp(Tone::Bad, "dead"), "✗ dead");
    }

    #[test]
    fn tables_align_and_give_way_on_a_narrow_terminal() {
        let rows = vec![
            vec![Cell::from("web"), Cell::from("nginx:1.27-alpine-with-a-very-long-tag"), Cell::lamp(Tone::Run, "running")],
            vec![Cell::from("database"), Cell::from("postgres:17"), Cell::lamp(Tone::Off, "exited")],
        ];
        let (mut out, stdout, _) = Out::memory();
        out.table(&["NAME", "IMAGE", "STATE"], &rows, Some(1));
        assert_eq!(
            stdout.text(),
            "NAME      IMAGE                                   STATE\nweb       nginx:1.27-alpine-with-a-very-long-tag  running\ndatabase  postgres:17                             exited\n"
        );
        let (mut out, stdout, _) = Out::terminal(40);
        out.table(&["NAME", "IMAGE", "STATE"], &rows, Some(1));
        let text = stdout.text();
        assert!(text.lines().all(|l| l.chars().count() <= 40), "{text}");
        assert!(text.contains("nginx:1.27-alpine-…  ● running"), "{text}");
    }

    #[test]
    fn a_progress_line_is_cleared_before_anything_else_prints() {
        let rows = vec![vec![Cell::from("docker.io"), Cell::lamp(Tone::Ok, "healthy")]];
        let (mut out, _, stderr) = Out::terminal(80);
        out.progress("Checking each mirror…");
        out.table(&["REGISTRY", "HEALTH"], &rows, None);
        assert_eq!(stderr.text(), format!("\rChecking each mirror…\r{}\r", " ".repeat(21)), "cleared before the table");
        let (mut out, _, stderr) = Out::terminal(80);
        out.progress("Writing web.tar: 40 MB");
        out.progress("Writing web.tar: 9 MB");
        out.json_line(&json!({ "done": true }));
        assert_eq!(stderr.text(), format!("\rWriting web.tar: 40 MB\rWriting web.tar: 9 MB \r{}\r", " ".repeat(21)), "a shorter line covers a longer one");
        let (mut piped, _, stderr) = Out::memory();
        piped.progress("Checking each mirror…");
        piped.table(&["REGISTRY", "HEALTH"], &rows, None);
        assert_eq!(stderr.text(), "", "only a terminal shows progress");
    }

    #[test]
    fn a_failure_says_what_happened_then_what_to_do() {
        let (mut out, _, stderr) = Out::memory();
        out.failure(&Failure::not_found("There's no container named web.").with_detail("No such object: web").with_hint("Run quayside ps --all."), false);
        assert_eq!(stderr.text(), "Error: There's no container named web.\n  No such object: web\nRun quayside ps --all.\n");
        let (mut out, _, stderr) = Out::memory();
        out.failure(&Failure::not_found("There's no container named wéb."), true);
        assert_eq!(stderr.text(), "{\"error\":{\"code\":\"notFound\",\"message\":\"There's no container named w\\u00e9b.\"}}\n");
    }
}
