//! A Dockerfile parser that keeps every instruction's place in the file, so findings point at exact
//! lines and fixes replace exactly those lines. It follows BuildKit's Dockerfile frontend: parser
//! directives at the top (`# syntax`, `# escape`, `# check`), line continuations with the escape
//! character, comments and blank lines inside continuations dropped, heredocs (`<<EOF`, `<<-EOF`,
//! quoted delimiters), flags before the arguments, and exec (JSON) or shell form.

use std::collections::BTreeMap;

/// Every instruction BuildKit knows.
pub const KEYWORDS: [&str; 18] = [
    "FROM",
    "RUN",
    "CMD",
    "LABEL",
    "MAINTAINER",
    "EXPOSE",
    "ENV",
    "ADD",
    "COPY",
    "ENTRYPOINT",
    "VOLUME",
    "USER",
    "WORKDIR",
    "ARG",
    "ONBUILD",
    "STOPSIGNAL",
    "HEALTHCHECK",
    "SHELL",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Flag {
    pub name: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Heredoc {
    pub name: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Instruction {
    /// Upper case: `RUN`.
    pub keyword: String,
    /// As written: `run`.
    pub written: String,
    /// First and last line, from 1. A heredoc's lines belong to its instruction.
    pub line: usize,
    pub end_line: usize,
    pub flags: Vec<Flag>,
    /// Everything after the flags, with continuations joined as BuildKit joins them.
    pub args: String,
    /// The arguments as a JSON array, when they are one (exec form).
    pub json: Option<Vec<String>>,
    pub heredocs: Vec<Heredoc>,
    /// Index into `Parsed::stages`; `None` before the first FROM.
    pub stage: Option<usize>,
    /// Rules a `# quayside ignore=` comment right above it turns off.
    pub ignore: Vec<String>,
}

impl Instruction {
    pub fn flag(&self, name: &str) -> Option<&Flag> {
        self.flags.iter().find(|f| f.name.eq_ignore_ascii_case(name))
    }

    pub fn flag_value(&self, name: &str) -> Option<&str> {
        self.flag(name).and_then(|f| f.value.as_deref())
    }

    /// The arguments with runs of whitespace collapsed, for matching commands.
    pub fn squashed(&self) -> String {
        self.args.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Shell-form command text, or an exec form's words joined, plus any heredoc bodies.
    pub fn command_text(&self) -> String {
        let mut text = match &self.json {
            Some(words) => words.join(" "),
            None => self.squashed(),
        };
        for h in &self.heredocs {
            text.push('\n');
            text.push_str(&h.body);
        }
        text
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    pub index: usize,
    pub name: Option<String>,
    /// The image or stage it starts from, as written (variables not expanded).
    pub base: String,
    pub platform: Option<String>,
    pub line: usize,
    /// Indexes into `Parsed::instructions`, the FROM included.
    pub instructions: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Parsed {
    /// The file's lines, without line endings.
    pub lines: Vec<String>,
    pub escape: char,
    /// Parser directives by lower-case name, with their line.
    pub directives: BTreeMap<String, (String, usize)>,
    pub instructions: Vec<Instruction>,
    pub stages: Vec<Stage>,
    /// Global ARGs (before the first FROM): name and default.
    pub global_args: Vec<(String, Option<String>)>,
    pub errors: Vec<ParseError>,
}

impl Parsed {
    pub fn final_stage(&self) -> Option<&Stage> {
        self.stages.last()
    }

    pub fn stage_instructions(&self, stage: &Stage) -> impl Iterator<Item = &Instruction> {
        stage.instructions.iter().map(|&i| &self.instructions[i])
    }

    /// Docker's `# check=skip=Name,Other` (or `skip=all`), lower-cased.
    pub fn skipped_checks(&self) -> Vec<String> {
        let Some((value, _)) = self.directives.get("check") else { return Vec::new() };
        value
            .split(';')
            .filter_map(|part| part.trim().strip_prefix("skip="))
            .flat_map(|list| list.split(','))
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    }
}

fn is_directive(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix('#')?.trim();
    let (name, value) = rest.split_once('=')?;
    let name = name.trim();
    (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then(|| (name.to_ascii_lowercase(), value.trim().to_string()))
}

/// `# quayside ignore=rule-a,rule-b`.
fn ignore_comment(line: &str) -> Option<Vec<String>> {
    let rest = line.trim().strip_prefix('#')?.trim();
    let rest = rest.strip_prefix("quayside")?.trim_start();
    let list = rest.strip_prefix("ignore=")?;
    Some(list.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect())
}

/// The line without its trailing escape character, when it ends with one (after trailing spaces).
fn continued(line: &str, escape: char) -> Option<&str> {
    line.trim_end().strip_suffix(escape)
}

/// Heredoc markers in an instruction's arguments: `<<EOF`, `<<-EOF`, `<<"EOF"`, `<<'EOF'`.
fn heredoc_markers(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i + 2 < bytes.len() {
        let c = bytes[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if c == b'"' || c == b'\'' {
            quote = Some(c);
            i += 1;
            continue;
        }
        if c == b'<' && bytes[i + 1] == b'<' && (i == 0 || bytes[i - 1] != b'<') {
            let mut j = i + 2;
            let strip = bytes.get(j) == Some(&b'-');
            if strip {
                j += 1;
            }
            let q = bytes.get(j).copied().filter(|&b| b == b'"' || b == b'\'');
            if q.is_some() {
                j += 1;
            }
            let start = j;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j > start && (q.is_none() || bytes.get(j).copied() == q) {
                out.push((text[start..j].to_string(), strip));
                i = j + usize::from(q.is_some());
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Splits `--flag=value --other rest` into flags and the rest.
fn split_flags(text: &str) -> (Vec<Flag>, String) {
    let mut flags = Vec::new();
    let mut rest = text.trim_start();
    while let Some(after) = rest.strip_prefix("--") {
        let end = after.find(char::is_whitespace).unwrap_or(after.len());
        let word = &after[..end];
        if word.is_empty() {
            break;
        }
        let (name, value) = match word.split_once('=') {
            Some((n, v)) => (n, Some(v.trim_matches('"').to_string())),
            None => (word, None),
        };
        flags.push(Flag { name: name.to_ascii_lowercase(), value });
        rest = after[end..].trim_start();
    }
    (flags, rest.to_string())
}

fn json_array(text: &str) -> Option<Vec<String>> {
    let t = text.trim();
    if !t.starts_with('[') {
        return None;
    }
    serde_json::from_str::<Vec<String>>(t).ok()
}

/// `FROM [--platform=x] image [AS name]`.
fn parse_from(args: &str) -> (String, Option<String>) {
    let words: Vec<&str> = args.split_whitespace().collect();
    let base = words.first().map(|s| (*s).to_string()).unwrap_or_default();
    let name = match words.as_slice() {
        [_, as_kw, name, ..] if as_kw.eq_ignore_ascii_case("as") => Some((*name).to_string()),
        _ => None,
    };
    (base, name)
}

pub fn parse(source: &str) -> Parsed {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let text = text.strip_suffix('\n').unwrap_or(text);
    let lines: Vec<String> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
    let mut p = Parsed { escape: '\\', ..Parsed::default() };

    // Parser directives: only at the very top, before any comment, blank line or instruction.
    let mut i = 0;
    while i < lines.len() {
        match is_directive(&lines[i]) {
            Some((name, value)) if !p.directives.contains_key(&name) => {
                if name == "escape" {
                    match value.as_str() {
                        "\\" => p.escape = '\\',
                        "`" => p.escape = '`',
                        _ => p.errors.push(ParseError { line: i + 1, message: format!("The escape directive takes \\ or `, not {value}.") }),
                    }
                }
                p.directives.insert(name, (value, i + 1));
                i += 1;
            }
            _ => break,
        }
    }

    let mut pending_ignore: Vec<String> = Vec::new();
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            pending_ignore.clear();
            i += 1;
            continue;
        }
        if trimmed.starts_with('#') {
            if let Some(rules) = ignore_comment(trimmed) {
                pending_ignore.extend(rules);
            }
            i += 1;
            continue;
        }
        let start = i;
        // Join continuation lines; comment and blank lines inside a continuation are dropped.
        let mut logical = String::new();
        loop {
            match continued(&lines[i], p.escape) {
                Some(head) => {
                    logical.push_str(head);
                    let mut next = i + 1;
                    while next < lines.len() && (lines[next].trim().is_empty() || lines[next].trim_start().starts_with('#')) {
                        next += 1;
                    }
                    if next >= lines.len() {
                        break;
                    }
                    i = next;
                }
                None => {
                    logical.push_str(&lines[i]);
                    break;
                }
            }
        }
        let mut end = i;
        i += 1;

        let body = logical.trim_start();
        let word_end = body.find(char::is_whitespace).unwrap_or(body.len());
        let written = body[..word_end].to_string();
        let keyword = written.to_ascii_uppercase();
        let after = &body[word_end..];
        let (flags, args) =
            if matches!(keyword.as_str(), "RUN" | "COPY" | "ADD" | "FROM" | "HEALTHCHECK") { split_flags(after) } else { (Vec::new(), after.to_string()) };
        let args = args.trim().to_string();

        let mut heredocs = Vec::new();
        if matches!(keyword.as_str(), "RUN" | "COPY" | "ADD") && !args.starts_with('[') {
            for (name, strip) in heredoc_markers(&args) {
                let mut body_lines = Vec::new();
                let mut closed = false;
                while i < lines.len() {
                    let l = &lines[i];
                    i += 1;
                    let check = if strip { l.trim_start_matches('\t') } else { l.as_str() };
                    if check == name {
                        closed = true;
                        break;
                    }
                    body_lines.push(check.to_string());
                }
                end = i - 1;
                if !closed {
                    p.errors.push(ParseError { line: start + 1, message: format!("The heredoc <<{name} never ends: there's no line with just {name}.") });
                }
                heredocs.push(Heredoc { name, body: body_lines.join("\n") });
            }
        }

        let json = match keyword.as_str() {
            "RUN" | "CMD" | "ENTRYPOINT" | "SHELL" | "VOLUME" | "ADD" | "COPY" => json_array(&args),
            "HEALTHCHECK" => args.get(..3).filter(|w| w.eq_ignore_ascii_case("CMD")).and_then(|_| json_array(&args[3..])),
            _ => None,
        };

        if !KEYWORDS.contains(&keyword.as_str()) {
            p.errors.push(ParseError { line: start + 1, message: format!("{written} isn't a Dockerfile instruction.") });
        }

        let index = p.instructions.len();
        let mut ins = Instruction {
            keyword: keyword.clone(),
            written,
            line: start + 1,
            end_line: end + 1,
            flags,
            args,
            json,
            heredocs,
            stage: p.stages.len().checked_sub(1),
            ignore: std::mem::take(&mut pending_ignore),
        };
        if keyword == "FROM" {
            let (base, name) = parse_from(&ins.args);
            let stage = p.stages.len();
            ins.stage = Some(stage);
            p.stages.push(Stage {
                index: stage,
                name,
                base,
                platform: ins.flag_value("platform").map(str::to_string),
                line: start + 1,
                instructions: vec![index],
            });
        } else if let Some(s) = ins.stage {
            p.stages[s].instructions.push(index);
        } else if keyword == "ARG" {
            p.global_args.extend(arg_decls(&ins.args));
        } else if KEYWORDS.contains(&keyword.as_str()) {
            p.errors.push(ParseError { line: start + 1, message: format!("{keyword} comes before the first FROM. Only ARG can.") });
        }
        p.instructions.push(ins);
    }
    p.lines = lines;
    if p.stages.is_empty() && p.errors.is_empty() {
        p.errors.push(ParseError { line: 1, message: "There's no FROM line, so there's nothing to build.".into() });
    }
    p
}

/// `ARG a=1 b` -> [(a, Some(1)), (b, None)].
pub fn arg_decls(args: &str) -> Vec<(String, Option<String>)> {
    args.split_whitespace()
        .map(|decl| match decl.split_once('=') {
            Some((k, v)) => (k.to_string(), Some(v.trim_matches('"').trim_matches('\'').to_string())),
            None => (decl.to_string(), None),
        })
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

/// `ENV a=1 b="two words"` or the old `ENV a 1`: names and values.
pub fn env_decls(args: &str) -> Vec<(String, String)> {
    let t = args.trim();
    let first = t.split_whitespace().next().unwrap_or("");
    if !first.contains('=') {
        let mut parts = t.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or("").to_string();
        return if name.is_empty() { Vec::new() } else { vec![(name, parts.next().unwrap_or("").trim().to_string())] };
    }
    let mut out = Vec::new();
    let mut chars = t.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        let mut name = String::new();
        while let Some(&c) = chars.peek() {
            if c == '=' || c.is_whitespace() {
                break;
            }
            name.push(c);
            chars.next();
        }
        if name.is_empty() {
            break;
        }
        let mut value = String::new();
        if chars.peek() == Some(&'=') {
            chars.next();
            let quote = chars.peek().copied().filter(|c| *c == '"' || *c == '\'');
            if let Some(q) = quote {
                chars.next();
                for c in chars.by_ref() {
                    if c == q {
                        break;
                    }
                    value.push(c);
                }
            } else {
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() {
                        break;
                    }
                    value.push(c);
                    chars.next();
                }
            }
        }
        out.push((name, value));
    }
    out
}

/// Variable names referenced as `$NAME`, `${NAME}` or `${NAME:-x}`.
pub fn variables(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' && (i == 0 || b[i - 1] != b'\\') {
            let braced = b.get(i + 1) == Some(&b'{');
            let start = i + 1 + usize::from(braced);
            let mut j = start;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                j += 1;
            }
            if j > start && !b[start].is_ascii_digit() {
                out.push(text[start..j].to_string());
            }
            i = j.max(i + 1);
            continue;
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_directives_continuations_and_comments_inside_them() {
        let p = parse(
            "# syntax=docker/dockerfile:1\n# check=skip=JSONArgsRecommended\n\nFROM node:22 AS build\nRUN apt-get update && \\\n    # a comment\n\n    apt-get install -y git\nCMD [\"node\", \"app.js\"]\n",
        );
        assert_eq!(p.directives["syntax"].0, "docker/dockerfile:1");
        assert_eq!(p.skipped_checks(), vec!["jsonargsrecommended"]);
        let run = &p.instructions[1];
        assert_eq!((run.line, run.end_line), (5, 8));
        assert_eq!(run.squashed(), "apt-get update && apt-get install -y git");
        assert_eq!(p.instructions[2].json.as_deref(), Some(&["node".to_string(), "app.js".to_string()][..]));
        assert_eq!(p.stages[0].name.as_deref(), Some("build"));
        assert!(p.errors.is_empty(), "{:?}", p.errors);
        assert_eq!(p.lines.len(), 9);
    }

    #[test]
    fn a_directive_after_a_comment_is_just_a_comment() {
        let p = parse("# hello\n# escape=`\nFROM scratch\n");
        assert_eq!(p.escape, '\\');
        assert!(p.directives.is_empty());
    }

    #[test]
    fn honors_the_backtick_escape_and_crlf_and_a_bom() {
        let p = parse("\u{feff}# escape=`\r\nFROM mcr.microsoft.com/windows/nanoserver\r\nRUN dir `\r\n  C:\\\r\n");
        assert_eq!(p.escape, '`');
        assert_eq!(p.instructions[1].squashed(), "dir C:\\");
        assert_eq!(p.instructions[1].end_line, 4);
    }

    #[test]
    fn heredocs_belong_to_their_instruction() {
        let p = parse("FROM alpine\nRUN <<EOF\napk add curl\necho done\nEOF\nCOPY <<-'CONF' /etc/app.conf\n\tport=80\n\tCONF\nUSER app\n");
        let run = &p.instructions[1];
        assert_eq!(run.heredocs[0].body, "apk add curl\necho done");
        assert_eq!((run.line, run.end_line), (2, 5));
        let copy = &p.instructions[2];
        assert_eq!(copy.heredocs[0].body, "port=80");
        assert_eq!(copy.end_line, 8);
        assert_eq!(p.instructions[3].keyword, "USER");
    }

    #[test]
    fn flags_stages_args_and_unknown_instructions() {
        let p = parse(
            "ARG BASE=node:22\nFROM --platform=$BUILDPLATFORM ${BASE} AS deps\nRUN --mount=type=cache,target=/root/.npm npm ci\nFROM deps\nCOPY --from=deps --chown=app /app /app\nRUNN x\n",
        );
        assert_eq!(p.global_args, vec![("BASE".to_string(), Some("node:22".to_string()))]);
        assert_eq!(p.stages[0].platform.as_deref(), Some("$BUILDPLATFORM"));
        assert_eq!(p.stages[0].base, "${BASE}");
        assert_eq!(p.instructions[2].flag_value("mount"), Some("type=cache,target=/root/.npm"));
        assert_eq!(p.instructions[2].args, "npm ci");
        assert_eq!(p.instructions[4].flag_value("from"), Some("deps"));
        assert_eq!(p.errors.len(), 1);
        assert_eq!(p.errors[0].line, 6);
    }

    #[test]
    fn ignore_comments_attach_to_the_next_instruction() {
        let p = parse("FROM node\n# quayside ignore=runs-as-root, shell-form-cmd\nCMD node app.js\n");
        assert_eq!(p.instructions[1].ignore, vec!["runs-as-root", "shell-form-cmd"]);
    }

    #[test]
    fn env_and_variables() {
        assert_eq!(env_decls("A=1 B=\"two words\" C"), vec![("A".into(), "1".into()), ("B".into(), "two words".into()), ("C".into(), String::new())]);
        assert_eq!(env_decls("PATH /usr/bin:/bin"), vec![("PATH".into(), "/usr/bin:/bin".into())]);
        assert_eq!(variables("${A:-x} $B_2 \\$C $1"), vec!["A", "B_2"]);
    }

    #[test]
    fn a_file_without_from_says_so() {
        let p = parse("RUN echo hi\n");
        assert!(p.errors.iter().any(|e| e.message.contains("before the first FROM")));
        assert!(parse("# just a comment\n").errors[0].message.contains("no FROM"));
    }
}
