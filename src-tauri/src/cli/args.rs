//! Arguments: how a command describes them, and reading a command line against that description.
//! The same description writes each command's help and drives shell completion.

use std::collections::{BTreeMap, BTreeSet};

use super::{Command, Failure};

/// What one argument is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `--all` or `-a`: on when it's there.
    Flag,
    /// `--tail 100`, `--tail=100` or `-n 100`, with a placeholder for its value such as `<n>`.
    Value(&'static str),
    /// A word in its place, such as a container's name.
    Positional { required: bool },
    /// The words after the positionals, kept as they are: the command `sandbox exec` runs.
    Rest { required: bool },
    /// Any number of words after the positionals, with options still read among them: the targets
    /// `bake` builds.
    Many,
}

/// Where completions for an argument come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Complete {
    Nothing,
    /// A fixed list; anything else is refused.
    Choices(&'static [&'static str]),
    /// Words worth offering; others are allowed too.
    Suggest(&'static [&'static str]),
    /// Files and folders, from the shell.
    Files,
    /// The engines this OS can run.
    Engines,
    /// What the running app answers to this method: a list of names, or of `[name, description]`.
    /// It's asked only when Quayside is already running.
    App(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct Arg {
    pub name: &'static str,
    pub short: Option<char>,
    pub kind: Kind,
    pub help: &'static str,
    pub complete: Complete,
}

impl Arg {
    pub const fn flag(name: &'static str, short: Option<char>, help: &'static str) -> Arg {
        Arg { name, short, kind: Kind::Flag, help, complete: Complete::Nothing }
    }

    pub const fn value(name: &'static str, short: Option<char>, placeholder: &'static str, help: &'static str) -> Arg {
        Arg { name, short, kind: Kind::Value(placeholder), help, complete: Complete::Nothing }
    }

    /// A word the command needs.
    pub const fn positional(name: &'static str, help: &'static str) -> Arg {
        Arg { name, short: None, kind: Kind::Positional { required: true }, help, complete: Complete::Nothing }
    }

    /// A word the command can do without.
    pub const fn optional(name: &'static str, help: &'static str) -> Arg {
        Arg { name, short: None, kind: Kind::Positional { required: false }, help, complete: Complete::Nothing }
    }

    pub const fn rest(name: &'static str, help: &'static str) -> Arg {
        Arg { name, short: None, kind: Kind::Rest { required: true }, help, complete: Complete::Nothing }
    }

    /// Words after the positionals that may be left out.
    pub const fn rest_optional(name: &'static str, help: &'static str) -> Arg {
        Arg { name, short: None, kind: Kind::Rest { required: false }, help, complete: Complete::Nothing }
    }

    /// Any number of words, options allowed among them (`Parsed::rest` has them).
    pub const fn many(name: &'static str, help: &'static str) -> Arg {
        Arg { name, short: None, kind: Kind::Many, help, complete: Complete::Nothing }
    }

    pub const fn complete(self, complete: Complete) -> Arg {
        Arg { complete, ..self }
    }

    pub fn is_option(&self) -> bool {
        matches!(self.kind, Kind::Flag | Kind::Value(_))
    }
}

/// Options every command takes.
pub const GLOBAL: &[Arg] = &[
    Arg::flag("json", None, "Print JSON for scripts instead of text"),
    Arg::flag("no-launch", None, "Fail instead of starting Quayside when it isn't running"),
    Arg::flag("help", Some('h'), "Show this help"),
];

/// A command line read against a command's arguments.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Parsed {
    flags: BTreeSet<&'static str>,
    values: BTreeMap<&'static str, String>,
    /// Every value an option was given, for options that can be repeated (`--label a=1 --label b=2`).
    repeated: BTreeMap<&'static str, Vec<String>>,
    positionals: BTreeMap<&'static str, String>,
    rest: Vec<String>,
}

impl Parsed {
    pub fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }

    /// An option's value; the last one when it was given more than once.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// Every value an option was given, in order.
    pub fn values(&self, name: &str) -> Vec<&str> {
        self.repeated.get(name).map(|all| all.iter().map(String::as_str).collect()).unwrap_or_default()
    }

    fn set(&mut self, name: &'static str, value: String) {
        self.repeated.entry(name).or_default().push(value.clone());
        self.values.insert(name, value);
    }

    pub fn positional(&self, name: &str) -> Option<&str> {
        self.positionals.get(name).map(String::as_str)
    }

    /// A positional the command's description marks required, so parsing already checked it's there.
    pub fn required(&self, name: &str) -> &str {
        self.positional(name).unwrap_or_default()
    }

    pub fn rest(&self) -> &[String] {
        &self.rest
    }

    /// A number option, checked against its range.
    pub fn number(&self, name: &str, default: u64, max: u64) -> Result<u64, Failure> {
        match self.value(name) {
            None => Ok(default),
            Some(text) => match text.parse::<u64>() {
                Ok(n) if n <= max => Ok(n),
                _ => Err(Failure::usage(format!("--{name} takes a whole number from 0 to {max}."))),
            },
        }
    }
}

/// Words that look like an option rather than a value: `-1` is a value.
fn optionish(word: &str) -> bool {
    word.len() > 1 && word.starts_with('-') && !word[1..].chars().all(|c| c.is_ascii_digit())
}

/// Reads `words`, the command line after the command's own name, against its arguments and the
/// global options.
pub fn parse(command: &Command, path: &str, words: &[String]) -> Result<Parsed, Failure> {
    let args: Vec<&Arg> = command.args.iter().chain(GLOBAL).collect();
    let positionals: Vec<&Arg> = args.iter().copied().filter(|a| matches!(a.kind, Kind::Positional { .. })).collect();
    let takes_rest = args.iter().any(|a| matches!(a.kind, Kind::Rest { .. }));
    let takes_many = args.iter().any(|a| a.kind == Kind::Many);
    let mut parsed = Parsed::default();
    let mut placed = 0;
    let mut options_done = false;
    let mut i = 0;
    while i < words.len() {
        let word = &words[i];
        i += 1;
        if !options_done && word == "--" {
            options_done = true;
            continue;
        }
        if !options_done && optionish(word) {
            if let Some(long) = word.strip_prefix("--") {
                let (name, inline) = match long.split_once('=') {
                    Some((name, value)) => (name, Some(value.to_string())),
                    None => (long, None),
                };
                let Some(arg) = args.iter().find(|a| a.is_option() && a.name == name) else {
                    return Err(unknown_option(path, &format!("--{name}"), &args));
                };
                match arg.kind {
                    Kind::Flag if inline.is_some() => return Err(Failure::usage(format!("--{name} doesn't take a value.")).with_hint(help_hint(path))),
                    Kind::Flag => {
                        parsed.flags.insert(arg.name);
                    }
                    _ => {
                        let value = match inline {
                            Some(value) => value,
                            None if i < words.len() => {
                                i += 1;
                                words[i - 1].clone()
                            }
                            None => return Err(missing_value(arg, path)),
                        };
                        parsed.set(arg.name, value);
                    }
                }
            } else {
                let cluster: Vec<char> = word[1..].chars().collect();
                let mut at = 0;
                while at < cluster.len() {
                    let c = cluster[at];
                    at += 1;
                    let Some(arg) = args.iter().find(|a| a.short == Some(c)) else {
                        return Err(unknown_option(path, &format!("-{c}"), &args));
                    };
                    if arg.kind == Kind::Flag {
                        parsed.flags.insert(arg.name);
                        continue;
                    }
                    let attached: String = cluster[at..].iter().collect();
                    let value = if !attached.is_empty() {
                        attached
                    } else if i < words.len() {
                        i += 1;
                        words[i - 1].clone()
                    } else {
                        return Err(missing_value(arg, path));
                    };
                    parsed.set(arg.name, value);
                    break;
                }
            }
            continue;
        }
        if placed < positionals.len() {
            parsed.positionals.insert(positionals[placed].name, word.clone());
            placed += 1;
            continue;
        }
        if takes_many {
            parsed.rest.push(word.clone());
            continue;
        }
        if takes_rest {
            // Everything from here belongs to the command being run, options and all.
            parsed.rest = words[i - 1..].to_vec();
            break;
        }
        let shown: String = word.chars().filter(|c| !c.is_control()).take(60).collect();
        return Err(Failure::usage(format!("quayside {path} doesn't take {shown}.")).with_hint(help_hint(path)));
    }
    if parsed.flag("help") {
        return Ok(parsed);
    }
    for (index, arg) in positionals.iter().enumerate() {
        if index >= placed && arg.kind == (Kind::Positional { required: true }) {
            return Err(Failure::usage(format!("quayside {path} needs <{}>.", arg.name)).with_hint(format!("Usage: {}", usage(command, path))));
        }
    }
    if parsed.rest.is_empty()
        && let Some(rest) = args.iter().find(|a| a.kind == (Kind::Rest { required: true }))
    {
        return Err(Failure::usage(format!("quayside {path} needs <{}>.", rest.name)).with_hint(format!("Usage: {}", usage(command, path))));
    }
    for arg in &args {
        let given: Vec<&String> = match arg.kind {
            Kind::Value(_) => parsed.repeated.get(arg.name).map(|all| all.iter().collect()).unwrap_or_default(),
            Kind::Positional { .. } => parsed.positionals.get(arg.name).into_iter().collect(),
            _ => Vec::new(),
        };
        let Complete::Choices(choices) = arg.complete else { continue };
        if let Some(value) = given.into_iter().find(|value| !choices.contains(&value.as_str())) {
            let shown: String = value.chars().filter(|c| !c.is_control()).take(40).collect();
            let what = if arg.is_option() { format!("--{}", arg.name) } else { format!("<{}>", arg.name) };
            let mut failure = Failure::usage(format!("{what} is one of {}, not {shown}.", list_or(choices)));
            if let Some(near) = closest(value, choices.iter().copied()) {
                failure = failure.with_hint(format!("Did you mean {near}?"));
            }
            return Err(failure);
        }
    }
    Ok(parsed)
}

fn missing_value(arg: &Arg, path: &str) -> Failure {
    let placeholder = match arg.kind {
        Kind::Value(p) => p,
        _ => "<value>",
    };
    Failure::usage(format!("--{} needs a value: --{} {placeholder}.", arg.name, arg.name)).with_hint(help_hint(path))
}

fn unknown_option(path: &str, given: &str, args: &[&Arg]) -> Failure {
    let shown: String = given.chars().filter(|c| !c.is_control()).take(40).collect();
    let names: Vec<String> = args.iter().filter(|a| a.is_option()).map(|a| format!("--{}", a.name)).collect();
    let failure = Failure::usage(format!("quayside {path} has no option {shown}."));
    match closest(given, names.iter().map(String::as_str)) {
        Some(near) => failure.with_hint(format!("Did you mean {near}? {}", help_hint(path))),
        None => failure.with_hint(help_hint(path)),
    }
}

pub fn help_hint(path: &str) -> String {
    format!("Run quayside {path} --help to see what it takes.")
}

/// "a, b or c"
pub fn list_or(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// "a, b and c"
pub fn list_and(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The candidate closest to `word`, when it's close enough to be a typo of it.
pub fn closest<'a>(word: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let word = word.to_ascii_lowercase();
    candidates
        .map(|c| (distance(&word, &c.to_ascii_lowercase()), c))
        .filter(|(d, c)| *d <= if c.len() <= 4 { 1 } else { 2 })
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c)
}

/// Edits between two words, a swap of neighbors counting as one.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// A command's usage line: `quayside logs <container> [options]`.
pub fn usage(command: &Command, path: &str) -> String {
    let mut line = format!("quayside {path}");
    if !command.subcommands.is_empty() {
        line.push_str(if command.default.is_some() { " [<command>]" } else { " <command>" });
    }
    for arg in command.args {
        match arg.kind {
            Kind::Positional { required: true } => line.push_str(&format!(" <{}>", arg.name)),
            Kind::Positional { required: false } => line.push_str(&format!(" [<{}>]", arg.name)),
            _ => {}
        }
    }
    line.push_str(" [options]");
    if let Some(rest) = command.args.iter().find(|a| matches!(a.kind, Kind::Rest { .. })) {
        line.push_str(&format!(" [--] <{}>...", rest.name));
    }
    if let Some(many) = command.args.iter().find(|a| a.kind == Kind::Many) {
        line.push_str(&format!(" [<{}>...]", many.name));
    }
    line
}

/// The help for one command.
pub fn help(command: &Command, path: &str) -> String {
    let mut text = format!("quayside {path}: {}\n\nUsage: {}\n", command.summary, usage(command, path));
    let visible: Vec<&Command> = command.subcommands.iter().filter(|c| !c.hidden).collect();
    if !visible.is_empty() {
        text.push_str("\nCommands:\n");
        let width = visible.iter().map(|c| c.name.len()).max().unwrap_or(0);
        for sub in visible {
            let default = if command.default == Some(sub.name) { " (the default)" } else { "" };
            text.push_str(&format!("  {:width$}  {}{default}\n", sub.name, sub.summary));
        }
    }
    let words: Vec<&Arg> = command.args.iter().filter(|a| !a.is_option()).collect();
    if !words.is_empty() {
        text.push_str("\nArguments:\n");
        let names: Vec<String> = words.iter().map(|a| format!("<{}>", a.name)).collect();
        let width = names.iter().map(String::len).max().unwrap_or(0);
        for (arg, name) in words.iter().zip(names) {
            text.push_str(&format!("  {name:width$}  {}\n", arg.help));
        }
    }
    text.push_str("\nOptions:\n");
    let options: Vec<(String, &str)> = command.args.iter().chain(GLOBAL).filter(|a| a.is_option()).map(|a| (option_label(a), a.help)).collect();
    let width = options.iter().map(|(label, _)| label.len()).max().unwrap_or(0);
    for (label, help) in options {
        text.push_str(&format!("  {label:width$}  {help}\n"));
    }
    if !command.examples.is_empty() {
        text.push_str("\nExamples:\n");
        let width = command.examples.iter().map(|(line, _)| line.len()).max().unwrap_or(0);
        for (line, what) in command.examples {
            text.push_str(&format!("  {line:width$}  {what}\n"));
        }
    }
    text
}

fn option_label(arg: &Arg) -> String {
    let short = arg.short.map_or_else(|| "    ".to_string(), |c| format!("-{c}, "));
    match arg.kind {
        Kind::Value(placeholder) => format!("{short}--{} {placeholder}", arg.name),
        _ => format!("{short}--{}", arg.name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Command;

    const LOGS: Command = Command {
        name: "logs",
        summary: "Show a container's logs",
        args: &[
            Arg::positional("container", "The container's name or ID"),
            Arg::flag("follow", Some('f'), "Keep printing new lines"),
            Arg::value("tail", Some('n'), "<n>", "Lines from the end"),
            Arg::value("since", None, "<when>", "Since when").complete(Complete::Choices(&["1h", "1d"])),
        ],
        ..Command::EMPTY
    };

    const EXEC: Command = Command {
        name: "exec",
        summary: "Run a command",
        args: &[Arg::positional("sandbox", "Which"), Arg::value("workdir", Some('w'), "<dir>", "Where"), Arg::rest("command", "What")],
        ..Command::EMPTY
    };

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn options_come_in_every_spelling() {
        for line in ["web -f --tail 50", "web --follow --tail=50", "-f -n 50 web", "web -fn50", "web -fn 50", "--json web -f -n50"] {
            let p = parse(&LOGS, "logs", &words(line)).unwrap_or_else(|e| panic!("{line}: {e:?}"));
            assert_eq!(p.positional("container"), Some("web"), "{line}");
            assert!(p.flag("follow"), "{line}");
            assert_eq!(p.value("tail"), Some("50"), "{line}");
        }
        assert!(parse(&LOGS, "logs", &words("web --json")).unwrap().flag("json"), "global options go anywhere");
        assert_eq!(parse(&LOGS, "logs", &words("-- -web")).unwrap().positional("container"), Some("-web"), "after -- a word is a word");
        assert_eq!(parse(&LOGS, "logs", &words("web -n -1")).unwrap().value("tail"), Some("-1"), "a negative number is a value");
        assert!(parse(&LOGS, "logs", &words("--help")).unwrap().flag("help"), "help needs nothing else");
    }

    #[test]
    fn mistakes_say_what_was_wrong_and_what_was_meant() {
        let failure = parse(&LOGS, "logs", &words("web --folow")).unwrap_err();
        assert_eq!(failure.exit_code(), 2);
        assert_eq!(failure.message, "quayside logs has no option --folow.");
        assert!(failure.hint.as_deref().unwrap().starts_with("Did you mean --follow?"));
        let missing = parse(&LOGS, "logs", &words("")).unwrap_err();
        assert_eq!(missing.message, "quayside logs needs <container>.");
        assert_eq!(missing.hint.as_deref(), Some("Usage: quayside logs <container> [options]"));
        assert_eq!(parse(&LOGS, "logs", &words("web --tail")).unwrap_err().message, "--tail needs a value: --tail <n>.");
        assert_eq!(parse(&LOGS, "logs", &words("web --follow=yes")).unwrap_err().message, "--follow doesn't take a value.");
        assert_eq!(parse(&LOGS, "logs", &words("web db")).unwrap_err().message, "quayside logs doesn't take db.");
        assert_eq!(parse(&LOGS, "logs", &words("web -x")).unwrap_err().message, "quayside logs has no option -x.");
        let choice = parse(&LOGS, "logs", &words("web --since 1x")).unwrap_err();
        assert_eq!(choice.message, "--since is one of 1h or 1d, not 1x.");
        assert_eq!(choice.hint.as_deref(), Some("Did you mean 1h?"));
    }

    #[test]
    fn a_command_to_run_keeps_its_own_options() {
        let p = parse(&EXEC, "sandbox exec", &words("box -w /src ls -la --json")).unwrap();
        assert_eq!(p.positional("sandbox"), Some("box"));
        assert_eq!(p.value("workdir"), Some("/src"));
        assert_eq!(p.rest(), ["ls", "-la", "--json"], "options after the command are the command's");
        assert!(!p.flag("json"));
        let p = parse(&EXEC, "sandbox exec", &words("box -- grep -r --help .")).unwrap();
        assert_eq!(p.rest(), ["grep", "-r", "--help", "."]);
        assert!(!p.flag("help"));
        assert_eq!(parse(&EXEC, "sandbox exec", &words("box")).unwrap_err().message, "quayside sandbox exec needs <command>.");
    }

    #[test]
    fn many_words_leave_options_among_them_as_options() {
        const BAKE: Command = Command {
            name: "bake",
            summary: "Build targets",
            args: &[Arg::flag("pull", None, "Pull first"), Arg::many("targets", "What to build")],
            ..Command::EMPTY
        };
        let p = parse(&BAKE, "bake", &words("api --pull web")).unwrap();
        assert_eq!(p.rest(), ["api", "web"]);
        assert!(p.flag("pull"));
        assert_eq!(parse(&BAKE, "bake", &words("-- --odd")).unwrap().rest(), ["--odd"]);
        assert!(parse(&BAKE, "bake", &words("")).unwrap().rest().is_empty());
        assert_eq!(usage(&BAKE, "bake"), "quayside bake [options] [<targets>...]");
    }

    #[test]
    fn numbers_are_checked() {
        let p = parse(&LOGS, "logs", &words("web -n 20000")).unwrap();
        assert_eq!(p.number("tail", 100, 10_000).unwrap_err().message, "--tail takes a whole number from 0 to 10000.");
        assert_eq!(parse(&LOGS, "logs", &words("web")).unwrap().number("tail", 100, 10_000).unwrap(), 100);
    }

    #[test]
    fn a_repeated_option_keeps_every_value_and_each_is_checked() {
        let p = parse(&LOGS, "logs", &words("web --since 1h -n 5 --since=1d -n7")).unwrap();
        assert_eq!(p.values("since"), ["1h", "1d"]);
        assert_eq!((p.value("since"), p.value("tail")), (Some("1d"), Some("7")), "the last one wins where one is read");
        assert!(p.values("follow").is_empty());
        assert_eq!(parse(&LOGS, "logs", &words("web --since 1x --since 1h")).unwrap_err().message, "--since is one of 1h or 1d, not 1x.");
    }

    #[test]
    fn typos_are_matched_to_what_was_meant() {
        let commands = ["status", "engines", "engine", "logs", "ps", "open"];
        assert_eq!(closest("stauts", commands.into_iter()), Some("status"));
        assert_eq!(closest("egnines", commands.into_iter()), Some("engines"));
        assert_eq!(closest("lgos", commands.into_iter()), Some("logs"));
        assert_eq!(closest("deploy", commands.into_iter()), None);
        assert_eq!(closest("px", commands.into_iter()), Some("ps"));
    }

    #[test]
    fn help_lists_arguments_options_and_examples() {
        let text = help(&LOGS, "logs");
        assert!(text.starts_with("quayside logs: Show a container's logs\n\nUsage: quayside logs <container> [options]\n"), "{text}");
        assert!(text.contains("  -f, --follow"), "{text}");
        assert!(text.contains("  -n, --tail <n>"), "{text}");
        assert!(text.contains("      --json"), "{text}");
        assert_eq!(usage(&EXEC, "sandbox exec"), "quayside sandbox exec <sandbox> [options] [--] <command>...");
    }
}
