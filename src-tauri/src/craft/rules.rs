//! Dockerfile checks: each rule is a pure function over the parsed file and its build context, and
//! each finding says what it found, why that matters, how to fix it, and, when the fix is
//! mechanical, the exact lines to change. Rule ids are stable: `# quayside ignore=<id>` on the
//! line above an instruction turns a rule off for it, and Docker's own `# check=skip=<Name>`
//! turns off the rules that mirror Docker's build checks.

use serde::Serialize;

use super::{
    context::ContextFacts,
    dockerfile::{Instruction, Parsed, Stage, arg_decls, env_decls, variables},
};
pub use crate::netdiag::findings::Severity;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Correctness,
    Security,
    Cache,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Dockerfile,
    Ignore,
}

/// Lines `start..=end` (from 1) become `text`. `end == start - 1` inserts before `start`.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub target: Target,
    pub start: usize,
    pub end: usize,
    pub text: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// `<rule>:<line>`, what fixes are asked for by.
    pub id: String,
    pub rule: &'static str,
    pub category: Category,
    pub severity: Severity,
    pub line: usize,
    pub end_line: usize,
    pub title: String,
    /// Why it matters.
    pub detail: String,
    pub fix: String,
    pub snippet: Option<String>,
    /// The Docker build check this mirrors, so `# check=skip=` turns it off too.
    pub docker_check: Option<&'static str>,
    pub fixable: bool,
    #[serde(skip)]
    pub edits: Vec<Edit>,
}

impl Finding {
    pub fn category_word(&self) -> &'static str {
        match self.category {
            Category::Correctness => "correctness",
            Category::Security => "security",
            Category::Cache => "build cache",
            Category::Size => "size",
        }
    }
}

struct Rule {
    id: &'static str,
    category: Category,
    severity: Severity,
    docker: Option<&'static str>,
}

const fn rule(id: &'static str, category: Category, severity: Severity, docker: Option<&'static str>) -> Rule {
    Rule { id, category, severity, docker }
}

use Category::{Cache, Correctness, Security, Size};
use Severity::{Note, Problem, Warning};

const PARSE_ERROR: Rule = rule("parse-error", Correctness, Problem, None);
const SHELL_FORM_CMD: Rule = rule("shell-form-cmd", Correctness, Warning, Some("JSONArgsRecommended"));
const SHELL_FORM_ENTRYPOINT: Rule = rule("shell-form-entrypoint", Correctness, Warning, Some("JSONArgsRecommended"));
const CMD_WRAPPED: Rule = rule("cmd-wrapped-by-entrypoint", Correctness, Problem, None);
const REPEATED: Rule = rule("repeated-instruction", Correctness, Warning, Some("MultipleInstructionsDisallowed"));
const RELATIVE_WORKDIR: Rule = rule("relative-workdir", Correctness, Warning, Some("WorkdirRelativePath"));
const CD_IN_RUN: Rule = rule("cd-in-run", Correctness, Note, None);
const ARG_NOT_IN_SCOPE: Rule = rule("arg-not-in-scope", Correctness, Warning, Some("UndefinedVar"));
const UNDEFINED_VARIABLE: Rule = rule("undefined-variable", Correctness, Note, Some("UndefinedVar"));
const UNKNOWN_STAGE: Rule = rule("copy-from-unknown-stage", Correctness, Problem, None);
const DUPLICATE_STAGE: Rule = rule("duplicate-stage-name", Correctness, Problem, Some("DuplicateStageName"));
const STAGE_CASING: Rule = rule("stage-name-casing", Correctness, Note, Some("StageNameCasing"));
const FROM_AS_CASING: Rule = rule("from-as-casing", Correctness, Note, Some("FromAsCasing"));
const INSTRUCTION_CASING: Rule = rule("instruction-casing", Correctness, Note, Some("ConsistentInstructionCasing"));
const EXPOSE_INVALID: Rule = rule("expose-invalid", Correctness, Problem, Some("ExposeInvalidFormat"));
const MAINTAINER: Rule = rule("maintainer-deprecated", Correctness, Note, Some("MaintainerDeprecated"));
const COPY_DEST: Rule = rule("copy-destination-not-folder", Correctness, Problem, None);
const LEGACY_KEY_VALUE: Rule = rule("legacy-key-value", Correctness, Note, Some("LegacyKeyValueFormat"));
const RUNS_AS_ROOT: Rule = rule("runs-as-root", Security, Warning, None);
const SECRET_IN_ENV: Rule = rule("secret-in-arg-or-env", Security, Problem, Some("SecretsUsedInArgOrEnv"));
const PIPE_TO_SHELL: Rule = rule("pipe-to-shell", Security, Warning, None);
const ADD_URL: Rule = rule("add-url-without-checksum", Security, Warning, None);
const SUDO: Rule = rule("sudo-in-run", Security, Warning, None);
const CHMOD_777: Rule = rule("chmod-777", Security, Warning, None);
const LATEST_TAG: Rule = rule("base-latest-tag", Security, Warning, None);
const UNPINNED: Rule = rule("base-not-pinned", Security, Note, None);
const EXPOSE_SSH: Rule = rule("expose-ssh", Security, Warning, None);
const APT_UPGRADE: Rule = rule("apt-upgrade", Security, Note, None);
const COPY_BEFORE_INSTALL: Rule = rule("copy-before-install", Cache, Warning, None);
const APT_UPDATE_ALONE: Rule = rule("apt-update-alone", Cache, Warning, None);
const CACHE_MOUNT: Rule = rule("cache-mount", Cache, Note, None);
const NO_DOCKERIGNORE: Rule = rule("no-dockerignore", Cache, Warning, None);
const DOCKERIGNORE_GAPS: Rule = rule("dockerignore-gaps", Cache, Warning, None);
const APT_NO_YES: Rule = rule("apt-install-without-yes", Correctness, Warning, None);
const APT_RECOMMENDS: Rule = rule("apt-install-recommends", Size, Warning, None);
const APT_LISTS: Rule = rule("apt-lists-left", Size, Warning, None);
const APK_CACHE: Rule = rule("apk-cache-left", Size, Warning, None);
const PIP_CACHE: Rule = rule("pip-cache-left", Size, Warning, None);
const YUM_CLEAN: Rule = rule("yum-cache-left", Size, Warning, None);
const SDK_IN_FINAL: Rule = rule("build-tools-in-final-image", Size, Warning, None);
const ADD_LOCAL: Rule = rule("add-instead-of-copy", Size, Warning, None);
const DEV_DEPENDENCIES: Rule = rule("dev-dependencies-in-final-image", Size, Note, None);
const MANY_RUNS: Rule = rule("consecutive-runs", Size, Note, None);
const SECRET_IN_SOURCE: Rule = rule("secret-in-source", Security, Problem, None);
const INSECURE_DOWNLOAD: Rule = rule("insecure-download", Security, Warning, None);
const INSECURE_BUILD: Rule = rule("insecure-build", Security, Warning, None);
const KEY_IN_IMAGE: Rule = rule("key-in-image", Security, Problem, None);
const BASE_EOL: Rule = rule("base-end-of-life", Security, Warning, None);

/// Every rule, so tests can hold the docs page to them.
#[cfg(test)]
pub const ALL: [&str; 48] = [
    PARSE_ERROR.id,
    SHELL_FORM_CMD.id,
    SHELL_FORM_ENTRYPOINT.id,
    CMD_WRAPPED.id,
    REPEATED.id,
    RELATIVE_WORKDIR.id,
    CD_IN_RUN.id,
    ARG_NOT_IN_SCOPE.id,
    UNDEFINED_VARIABLE.id,
    UNKNOWN_STAGE.id,
    DUPLICATE_STAGE.id,
    STAGE_CASING.id,
    FROM_AS_CASING.id,
    INSTRUCTION_CASING.id,
    EXPOSE_INVALID.id,
    MAINTAINER.id,
    COPY_DEST.id,
    LEGACY_KEY_VALUE.id,
    RUNS_AS_ROOT.id,
    SECRET_IN_ENV.id,
    PIPE_TO_SHELL.id,
    ADD_URL.id,
    SUDO.id,
    CHMOD_777.id,
    LATEST_TAG.id,
    UNPINNED.id,
    EXPOSE_SSH.id,
    APT_UPGRADE.id,
    COPY_BEFORE_INSTALL.id,
    APT_UPDATE_ALONE.id,
    CACHE_MOUNT.id,
    NO_DOCKERIGNORE.id,
    DOCKERIGNORE_GAPS.id,
    APT_NO_YES.id,
    APT_RECOMMENDS.id,
    APT_LISTS.id,
    APK_CACHE.id,
    PIP_CACHE.id,
    YUM_CLEAN.id,
    SDK_IN_FINAL.id,
    ADD_LOCAL.id,
    DEV_DEPENDENCIES.id,
    MANY_RUNS.id,
    SECRET_IN_SOURCE.id,
    INSECURE_DOWNLOAD.id,
    INSECURE_BUILD.id,
    KEY_IN_IMAGE.id,
    BASE_EOL.id,
];

struct Out<'a> {
    p: &'a Parsed,
    skipped: Vec<String>,
    findings: Vec<Finding>,
}

struct Text {
    title: String,
    detail: String,
    fix: String,
    snippet: Option<String>,
}

fn text(title: impl Into<String>, detail: impl Into<String>, fix: impl Into<String>, snippet: Option<String>) -> Text {
    Text { title: title.into(), detail: detail.into(), fix: fix.into(), snippet }
}

impl Out<'_> {
    fn push(&mut self, r: &Rule, at: Option<&Instruction>, lines: (usize, usize), t: Text, edits: Vec<Edit>) {
        self.push_as(r, r.severity, at, lines, t, edits);
    }

    /// `push`, at a severity other than the rule's own: a host network is a note where an
    /// insecure step is a warning, and a Debian release in LTS a note where an ended one is a warning.
    fn push_as(&mut self, r: &Rule, severity: Severity, at: Option<&Instruction>, lines: (usize, usize), t: Text, edits: Vec<Edit>) {
        if at.is_some_and(|i| i.ignore.iter().any(|x| x == r.id || x == "all")) {
            return;
        }
        if self.skipped.iter().any(|s| s == "all" || r.docker.is_some_and(|d| d.eq_ignore_ascii_case(s))) {
            return;
        }
        let id = format!("{}:{}", r.id, lines.0);
        if self.findings.iter().any(|f| f.id == id) {
            return;
        }
        self.findings.push(Finding {
            id,
            rule: r.id,
            category: r.category,
            severity,
            line: lines.0,
            end_line: lines.1,
            title: t.title,
            detail: t.detail,
            fix: t.fix,
            snippet: t.snippet,
            docker_check: r.docker,
            fixable: !edits.is_empty(),
            edits,
        });
    }

    fn at(&mut self, r: &Rule, ins: &Instruction, t: Text, edits: Vec<Edit>) {
        self.push(r, Some(ins), (ins.line, ins.end_line), t, edits);
    }

    fn at_as(&mut self, r: &Rule, severity: Severity, ins: &Instruction, t: Text, edits: Vec<Edit>) {
        self.push_as(r, severity, Some(ins), (ins.line, ins.end_line), t, edits);
    }
}

// ───────────── Edits ─────────────

fn replace(ins: &Instruction, text: String) -> Vec<Edit> {
    vec![Edit { target: Target::Dockerfile, start: ins.line, end: ins.end_line, text: text.split('\n').map(str::to_string).collect() }]
}

/// Replaces the first `from` in the instruction's own lines (not its heredoc bodies) with `to`.
fn replace_in(p: &Parsed, ins: &Instruction, from: &str, to: &str) -> Vec<Edit> {
    let last = if ins.heredocs.is_empty() { ins.end_line } else { ins.line };
    for n in ins.line..=last {
        let line = &p.lines[n - 1];
        if let Some(at) = line.find(from) {
            let changed = format!("{}{}{}", &line[..at], to, &line[at + from.len()..]);
            return vec![Edit { target: Target::Dockerfile, start: n, end: n, text: vec![changed] }];
        }
    }
    Vec::new()
}

/// `replace_in`, only when `from` appears once in the instruction's own lines, so taking out
/// curl's `-k` can't take out `sort -k` instead.
fn replace_once(p: &Parsed, ins: &Instruction, from: &str, to: &str) -> Vec<Edit> {
    let last = if ins.heredocs.is_empty() { ins.end_line } else { ins.line };
    let count: usize = (ins.line..=last).map(|n| p.lines[n - 1].matches(from).count()).sum();
    if count == 1 { replace_in(p, ins, from, to) } else { Vec::new() }
}

/// Adds ` && <command>` to the end of a shell-form RUN, on a continuation line.
fn append_command(p: &Parsed, ins: &Instruction, command: &str) -> Vec<Edit> {
    if !ins.heredocs.is_empty() || ins.json.is_some() {
        return Vec::new();
    }
    let last = &p.lines[ins.end_line - 1];
    let indent: String = p
        .lines
        .get(ins.line)
        .filter(|_| ins.end_line > ins.line)
        .map(|l| l.chars().take_while(|c| c.is_whitespace()).collect())
        .unwrap_or_else(|| "    ".into());
    vec![Edit {
        target: Target::Dockerfile,
        start: ins.end_line,
        end: ins.end_line,
        text: vec![format!("{} {}", last.trim_end(), p.escape), format!("{indent}&& {command}")],
    }]
}

fn insert_before(line: usize, text: &str) -> Vec<Edit> {
    vec![Edit { target: Target::Dockerfile, start: line, end: line - 1, text: text.split('\n').map(str::to_string).collect() }]
}

// ───────────── Helpers ─────────────

fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| c.is_whitespace() || c == ';' || c == '&' || c == '|' || c == '(' || c == ')').filter(|w| !w.is_empty()).collect()
}

/// The shell commands in a RUN: each `cmd args` between `&&`, `||`, `;` and `|`.
fn commands(ins: &Instruction) -> Vec<String> {
    let text = ins.command_text();
    text.split(['\n', ';'])
        .flat_map(|part| part.split("&&"))
        .flat_map(|part| part.split("||"))
        .map(|c| c.trim().trim_start_matches(['(', '{']).trim().to_string())
        .filter(|c| !c.is_empty())
        .collect()
}

fn has_word(ins: &Instruction, word: &str) -> bool {
    words(&ins.command_text()).contains(&word)
}

/// Whether a command runs `tool sub` (`apt-get install`), allowing flags in between.
fn runs(cmd: &str, tool: &str, subs: &[&str]) -> bool {
    let w: Vec<&str> = cmd.split_whitespace().collect();
    let Some(at) = w.iter().position(|x| *x == tool || x.ends_with(&format!("/{tool}"))) else { return false };
    subs.is_empty() || w[at + 1..].iter().find(|x| !x.starts_with('-')).is_some_and(|s| subs.contains(s))
}

fn has_cache_mount(ins: &Instruction, target_contains: &str) -> bool {
    ins.flags.iter().any(|f| f.name == "mount" && f.value.as_deref().is_some_and(|v| v.contains("type=cache") && v.contains(target_contains)))
}

/// Text with no shell features, so its words can become an exec-form array as they are.
fn simple_words(text: &str) -> Option<Vec<String>> {
    if text.is_empty() || text.chars().any(|c| "&|;<>$`'\"*?(){}[]~!#\\\n".contains(c)) {
        return None;
    }
    Some(text.split_whitespace().map(str::to_string).collect())
}

fn exec_form(keyword: &str, words: &[String]) -> String {
    format!("{keyword} {}", serde_json::to_string(words).unwrap_or_default())
}

fn image_name(base: &str) -> (&str, Option<&str>, bool) {
    // name[:tag][@digest]
    let (name_tag, digest) = match base.split_once('@') {
        Some((n, d)) => (n, Some(d)),
        None => (base, None),
    };
    let slash = name_tag.rfind('/').map_or(0, |i| i + 1);
    match name_tag[slash..].rfind(':') {
        Some(c) => (&name_tag[..slash + c], Some(&name_tag[slash + c + 1..]), digest.is_some()),
        None => (name_tag, None, digest.is_some()),
    }
}

fn is_stage_ref(p: &Parsed, base: &str, before: usize) -> bool {
    p.stages[..before].iter().any(|s| s.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(base)))
}

fn last_in<'a>(p: &'a Parsed, stage: &Stage, keyword: &str) -> Option<&'a Instruction> {
    stage.instructions.iter().rev().map(|&i| &p.instructions[i]).find(|i| i.keyword == keyword)
}

const PREDEFINED: [&str; 16] = [
    "BUILDPLATFORM",
    "BUILDOS",
    "BUILDARCH",
    "BUILDVARIANT",
    "TARGETPLATFORM",
    "TARGETOS",
    "TARGETARCH",
    "TARGETVARIANT",
    "TARGETSTAGE",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "FTP_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "BUILDKIT_SYNTAX",
    "SOURCE_DATE_EPOCH",
];
/// Variables base images commonly set, which a Dockerfile uses without declaring.
const COMMON_ENV: [&str; 14] = [
    "PATH",
    "HOME",
    "HOSTNAME",
    "LANG",
    "PWD",
    "USER",
    "JAVA_HOME",
    "GOPATH",
    "NODE_VERSION",
    "PYTHON_VERSION",
    "APP_UID",
    "APP_HOME",
    "DOTNET_VERSION",
    "ASPNET_VERSION",
];

/// `curl … | sh`, `wget -qO- … | sudo bash`.
static PIPED: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\b(curl|wget)\b[^|\n]*\|\s*(sudo\s+)?(ba|z|da)?sh\b").expect("pipe pattern"));

fn secret_like(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    crate::mcp::redact::secret_name(name) && !upper.contains("PUBLIC") && !upper.contains("GPG") && !upper.ends_with("_FILE") && !upper.ends_with("_PATH")
}

// ───────────── Rules ─────────────

fn exec_forms(o: &mut Out<'_>) {
    let p = o.p;
    for stage in &p.stages {
        for ins in p.stage_instructions(stage) {
            let (r, what) = match ins.keyword.as_str() {
                "CMD" => (&SHELL_FORM_CMD, "CMD"),
                "ENTRYPOINT" => (&SHELL_FORM_ENTRYPOINT, "ENTRYPOINT"),
                _ => continue,
            };
            if ins.json.is_some() || ins.args.is_empty() {
                continue;
            }
            let fixed = simple_words(&ins.args).map(|w| exec_form(&ins.written, &w));
            let snippet = fixed.clone().unwrap_or_else(|| format!("{what} [\"/bin/sh\", \"-c\", \"exec {}\"]", ins.squashed().replace('"', "\\\"")));
            let detail = if what == "CMD" {
                "In shell form Docker runs the command through /bin/sh -c, so the shell is process 1, not your program. The shell doesn't pass on SIGTERM, so docker stop waits 10 seconds and then kills the container without letting your program shut down cleanly."
            } else {
                "In shell form the entrypoint runs through /bin/sh -c, which ignores CMD and any arguments given to docker run, and makes the shell process 1 so your program never gets SIGTERM."
            };
            let edits = fixed.map(|f| replace(ins, f)).unwrap_or_default();
            let fix = if edits.is_empty() {
                "Use the JSON form. When you need shell features, start the command with exec so your program replaces the shell."
            } else {
                "Use the JSON (exec) form."
            };
            o.at(r, ins, text(format!("{what} uses shell form"), detail, fix, Some(snippet)), edits);
        }
    }
}

fn entrypoint_and_cmd(o: &mut Out<'_>) {
    let p = o.p;
    let Some(stage) = p.final_stage() else { return };
    let (Some(ep), Some(cmd)) = (last_in(p, stage, "ENTRYPOINT"), last_in(p, stage, "CMD")) else { return };
    if ep.json.is_some() && cmd.json.is_none() && !cmd.args.is_empty() {
        let fixed = simple_words(&cmd.args).map(|w| exec_form(&cmd.written, &w));
        let edits = fixed.clone().map(|f| replace(cmd, f)).unwrap_or_default();
        o.at(
            &CMD_WRAPPED,
            cmd,
            text(
                "CMD reaches the entrypoint as /bin/sh -c …",
                "With an exec-form ENTRYPOINT, CMD supplies its default arguments. A shell-form CMD becomes [\"/bin/sh\", \"-c\", \"…\"], so the entrypoint receives /bin/sh, -c and your command as its arguments, which is almost never what you meant.",
                "Write CMD in the JSON form, listing only the arguments the entrypoint should get.",
                fixed,
            ),
            edits,
        );
    }
}

fn repeated(o: &mut Out<'_>) {
    let p = o.p;
    for stage in &p.stages {
        for keyword in ["CMD", "ENTRYPOINT", "HEALTHCHECK"] {
            let all: Vec<&Instruction> = p.stage_instructions(stage).filter(|i| i.keyword == keyword).collect();
            if all.len() < 2 {
                continue;
            }
            for earlier in &all[..all.len() - 1] {
                o.at(
                    &REPEATED,
                    earlier,
                    text(
                        format!("Only the last {keyword} in a stage counts"),
                        format!("This stage has {} {keyword} instructions. Docker keeps the last one and ignores this one.", all.len()),
                        format!("Remove this {keyword}, or move what it does into the last one."),
                        None,
                    ),
                    vec![Edit { target: Target::Dockerfile, start: earlier.line, end: earlier.end_line, text: Vec::new() }],
                );
            }
        }
    }
}

fn workdirs(o: &mut Out<'_>) {
    let p = o.p;
    for stage in &p.stages {
        let mut absolute = false;
        for ins in p.stage_instructions(stage) {
            match ins.keyword.as_str() {
                "WORKDIR" => {
                    let dir = ins.args.trim().trim_matches('"');
                    let abs = dir.starts_with('/') || dir.starts_with('$') || dir.chars().nth(1) == Some(':');
                    if !abs && !absolute {
                        o.at(
                            &RELATIVE_WORKDIR,
                            ins,
                            text(
                                "WORKDIR is a relative path",
                                "A relative WORKDIR is resolved against the base image's working folder, which you don't control and which can change between base image versions.",
                                "Use an absolute path.",
                                Some(format!("WORKDIR /{dir}")),
                            ),
                            replace(ins, format!("{} /{dir}", ins.written)),
                        );
                    }
                    absolute |= abs;
                }
                "RUN" if ins.json.is_none() && ins.squashed().starts_with("cd ") => {
                    let dir = ins.squashed().trim_start_matches("cd ").split_whitespace().next().unwrap_or("").to_string();
                    o.at(
                        &CD_IN_RUN,
                        ins,
                        text(
                            "cd in RUN only lasts for that RUN",
                            "Each RUN starts a new shell, so the next instruction is back in the previous folder. Readers often miss that.",
                            "Set the folder with WORKDIR, which applies to every instruction after it.",
                            Some(format!("WORKDIR {dir}")),
                        ),
                        Vec::new(),
                    );
                }
                _ => {}
            }
        }
    }
}

fn scopes(o: &mut Out<'_>) {
    let p = o.p;
    let declared_anywhere: Vec<String> = p
        .instructions
        .iter()
        .flat_map(|i| match i.keyword.as_str() {
            "ARG" => arg_decls(&i.args).into_iter().map(|(k, _)| k).collect(),
            "ENV" => env_decls(&i.args).into_iter().map(|(k, _)| k).collect(),
            _ => Vec::new(),
        })
        .collect();
    let globals: Vec<&str> = p.global_args.iter().map(|(k, _)| k.as_str()).collect();
    for stage in &p.stages {
        let mut in_scope: Vec<String> = Vec::new();
        for ins in p.stage_instructions(stage) {
            match ins.keyword.as_str() {
                "FROM" => continue,
                "ARG" => in_scope.extend(arg_decls(&ins.args).into_iter().map(|(k, _)| k)),
                "RUN" => {}
                _ => {
                    let mut seen = Vec::new();
                    for var in variables(&ins.args) {
                        if in_scope.contains(&var) || PREDEFINED.contains(&var.as_str()) || seen.contains(&var) {
                            continue;
                        }
                        seen.push(var.clone());
                        if globals.contains(&var.as_str()) {
                            o.at(
                                &ARG_NOT_IN_SCOPE,
                                ins,
                                text(
                                    format!("${var} is empty here"),
                                    format!("{var} is declared with ARG before the first FROM. Those ARGs are only in scope for FROM lines; inside a stage the value is empty until you declare it again."),
                                    format!("Add ARG {var} to this stage, before it's used."),
                                    Some(format!("ARG {var}")),
                                ),
                                insert_before(stage.line + 1, &format!("ARG {var}")),
                            );
                        } else if !declared_anywhere.contains(&var) && !COMMON_ENV.contains(&var.as_str()) {
                            o.at(
                                &UNDEFINED_VARIABLE,
                                ins,
                                text(
                                    format!("${var} isn't declared"),
                                    format!("Nothing in this Dockerfile declares {var} with ARG or ENV, so unless the base image sets it, it's empty."),
                                    format!("Declare it with ARG {var} or ENV {var}=…, or check the spelling."),
                                    None,
                                ),
                                Vec::new(),
                            );
                        }
                    }
                    if ins.keyword == "ENV" {
                        in_scope.extend(env_decls(&ins.args).into_iter().map(|(k, _)| k));
                    }
                }
            }
        }
    }
}

fn stages(o: &mut Out<'_>) {
    let p = o.p;
    for (n, stage) in p.stages.iter().enumerate() {
        let from = &p.instructions[stage.instructions[0]];
        if let Some(name) = &stage.name {
            if p.stages[..n].iter().any(|s| s.name.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(name))) {
                o.at(
                    &DUPLICATE_STAGE,
                    from,
                    text(
                        format!("Another stage is already named {name}"),
                        "Stage names must be unique; references to it become ambiguous.",
                        "Rename one of the stages.",
                        None,
                    ),
                    Vec::new(),
                );
            }
            if name.chars().any(|c| c.is_ascii_uppercase()) {
                let lower = name.to_ascii_lowercase();
                o.at(
                    &STAGE_CASING,
                    from,
                    text(
                        "Stage names are usually lower case",
                        "Docker treats stage names case-insensitively and recommends lower case, so references read the same everywhere.",
                        "Use a lower-case name.",
                        Some(lower.clone()),
                    ),
                    replace_in(p, from, &format!(" {name}"), &format!(" {lower}")),
                );
            }
            let words: Vec<&str> = from.args.split_whitespace().collect();
            if let Some(as_kw) = words.get(1) {
                let upper_from = from.written.chars().all(|c| c.is_ascii_uppercase());
                let upper_as = as_kw.chars().all(|c| c.is_ascii_uppercase());
                if upper_from != upper_as {
                    let want = if upper_from { "AS" } else { "as" };
                    o.at(
                        &FROM_AS_CASING,
                        from,
                        text(
                            "FROM and AS use different cases",
                            "Docker's build checks flag mixed casing in FROM … AS so the file reads consistently.",
                            format!("Write {want} to match {}.", from.written),
                            None,
                        ),
                        replace_in(p, from, &format!(" {as_kw} "), &format!(" {want} ")),
                    );
                }
            }
        }
        for ins in p.stage_instructions(stage) {
            if !matches!(ins.keyword.as_str(), "COPY" | "ADD") {
                continue;
            }
            let Some(src) = ins.flag_value("from") else { continue };
            if src.contains('/') || src.contains(':') || src.contains('$') {
                continue;
            }
            let earlier = src.parse::<usize>().map(|i| i < n).unwrap_or_else(|_| is_stage_ref(p, src, n));
            if !earlier {
                let later = p.stages[n..].iter().any(|s| s.name.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(src)));
                o.at(
                    &UNKNOWN_STAGE,
                    ins,
                    text(
                        format!("--from={src} isn't an earlier stage"),
                        if later {
                            format!("{src} is this stage or a later one. A stage can only copy from stages above it.")
                        } else {
                            format!("No stage above this one is named {src}, so Docker tries to pull an image called {src} instead.")
                        },
                        "Name an earlier stage, or use a full image reference.",
                        None,
                    ),
                    Vec::new(),
                );
            }
        }
    }
}

fn casing(o: &mut Out<'_>) {
    let p = o.p;
    let upper = p.instructions.iter().filter(|i| i.written.chars().all(|c| !c.is_ascii_lowercase())).count();
    let lower = p.instructions.len() - upper;
    if upper == 0 || lower == 0 {
        return;
    }
    for ins in p.instructions.iter().filter(|i| i.written != i.keyword && dockerfile_keyword(&i.keyword)) {
        o.at(
            &INSTRUCTION_CASING,
            ins,
            text(
                format!("{} is written in a different case", ins.written),
                "Most instructions in this file are upper case. Mixed casing makes the file harder to scan.",
                format!("Write {}.", ins.keyword),
                None,
            ),
            replace_in(p, ins, &ins.written, &ins.keyword),
        );
    }
}

fn dockerfile_keyword(k: &str) -> bool {
    super::dockerfile::KEYWORDS.contains(&k)
}

fn exposes(o: &mut Out<'_>) {
    let p = o.p;
    for ins in p.instructions.iter().filter(|i| i.keyword == "EXPOSE") {
        for port in ins.args.split_whitespace() {
            if port.starts_with('$') {
                continue;
            }
            let (num, proto) = port.split_once('/').map_or((port, None), |(n, pr)| (n, Some(pr)));
            let valid_num = |s: &str| s.parse::<u16>().is_ok_and(|n| n > 0);
            let ok_num = match num.split_once('-') {
                Some((a, b)) => valid_num(a) && valid_num(b),
                None => valid_num(num),
            };
            let ok_proto = proto.is_none_or(|p| matches!(p.to_ascii_lowercase().as_str(), "tcp" | "udp" | "sctp"));
            if !ok_num || !ok_proto {
                let detail = if num.contains(':') {
                    "EXPOSE only documents the port the container listens on. Publishing a port on the host (host:container) is done with docker run -p or in compose."
                } else {
                    "EXPOSE takes a port number from 1 to 65535, optionally followed by /tcp or /udp."
                };
                o.at(
                    &EXPOSE_INVALID,
                    ins,
                    text(format!("EXPOSE {port} isn't a valid port"), detail, "Write the container port, such as EXPOSE 8080.", None),
                    Vec::new(),
                );
            } else if num == "22" {
                o.at(
                    &EXPOSE_SSH,
                    ins,
                    text("The image exposes SSH", "Running an SSH server in a container adds an attack surface and a long-lived credential. docker exec (or kubectl exec) gets you a shell without it.", "Remove the SSH server and EXPOSE 22, and use docker exec.", None),
                    Vec::new(),
                );
            }
        }
    }
}

fn legacy(o: &mut Out<'_>) {
    let p = o.p;
    for ins in &p.instructions {
        match ins.keyword.as_str() {
            "MAINTAINER" => {
                let who = ins.args.trim().trim_matches('"').replace('"', "\\\"");
                o.at(
                    &MAINTAINER,
                    ins,
                    text(
                        "MAINTAINER is deprecated",
                        "Docker deprecated MAINTAINER. The standard place for who maintains an image is the org.opencontainers.image.authors label.",
                        "Use a LABEL.",
                        None,
                    ),
                    replace(ins, format!("LABEL org.opencontainers.image.authors=\"{who}\"")),
                );
            }
            "ENV" | "LABEL" => {
                let first = ins.args.split_whitespace().next().unwrap_or("");
                if !first.is_empty() && !first.contains('=') {
                    let decl = env_decls(&ins.args);
                    let edits = match decl.as_slice() {
                        [(k, v)] if ins.line == ins.end_line => replace(ins, format!("{} {k}=\"{}\"", ins.written, v.trim_matches('"').replace('"', "\\\""))),
                        _ => Vec::new(),
                    };
                    o.at(
                        &LEGACY_KEY_VALUE,
                        ins,
                        text(
                            format!("{} key value is the old form", ins.keyword),
                            "The form without = sets only one variable and is ambiguous when the value has spaces. Docker recommends key=value.",
                            "Use key=value.",
                            None,
                        ),
                        edits,
                    );
                }
            }
            "COPY" | "ADD" if ins.json.is_none() && ins.heredocs.is_empty() => {
                let parts: Vec<&str> = ins.args.split_whitespace().collect();
                if parts.len() > 2 {
                    let dest = parts[parts.len() - 1];
                    if !dest.ends_with('/') && !dest.starts_with('$') {
                        o.at(
                            &COPY_DEST,
                            ins,
                            text(
                                format!("{} with several sources needs a folder", ins.keyword),
                                "When a COPY or ADD has more than one source, the destination must be a folder ending in /. Otherwise the build fails.",
                                "End the destination with /.",
                                None,
                            ),
                            replace_in(p, ins, &format!(" {dest}"), &format!(" {dest}/")),
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

/// A non-root user line for the final stage's base, and whether it already exists there.
fn user_for(base: &str) -> (String, bool) {
    let (name, tag, _) = image_name(base);
    let tag = tag.unwrap_or("");
    let short = name.rsplit('/').next().unwrap_or(name);
    if short == "node" {
        return ("USER node".into(), true);
    }
    if name.contains("dotnet/") || name.contains("dotnet-") {
        return ("USER $APP_UID".into(), true);
    }
    if tag.contains("alpine") || short == "alpine" {
        return ("RUN addgroup -S app && adduser -S -G app -u 10001 app\nUSER app".into(), false);
    }
    ("RUN useradd --create-home --uid 10001 app\nUSER app".into(), false)
}

fn root(o: &mut Out<'_>) {
    let p = o.p;
    let Some(stage) = p.final_stage() else { return };
    if stage.base.contains("nonroot") || stage.base.starts_with("cgr.dev/") {
        return;
    }
    let base = resolve_base(p, stage);
    let last_user = last_in(p, stage, "USER");
    let root = match last_user {
        None => true,
        Some(u) => matches!(u.args.trim().split(':').next(), Some("root" | "0")),
    };
    if !root {
        return;
    }
    let (snippet, exists) = user_for(&base);
    let at = last_in(p, stage, "CMD").into_iter().chain(last_in(p, stage, "ENTRYPOINT")).map(|i| i.line).min();
    let from = &p.instructions[stage.instructions[0]];
    let anchor = last_user.unwrap_or(from);
    let edits = match (exists, last_user, at) {
        (true, None, Some(line)) => insert_before(line, &snippet),
        _ => Vec::new(),
    };
    o.at(
        &RUNS_AS_ROOT,
        anchor,
        text(
            "The image runs as root",
            if last_user.is_some() {
                "The last USER in the final stage is root, so the container's process runs as root. Anyone who breaks into it starts with full control of the container, and of any host folders mounted into it."
            } else {
                "The final stage never sets USER, so the container's process runs as root. Anyone who breaks into it starts with full control of the container, and of any host folders mounted into it."
            },
            if exists { "Switch to the user the base image already has, before CMD or ENTRYPOINT." } else { "Create a user with a fixed UID and switch to it, after the steps that need root." },
            Some(snippet),
        ),
        edits,
    );
}

/// The final stage's base image, following references to earlier stages.
fn resolve_base(p: &Parsed, stage: &Stage) -> String {
    let mut base = stage.base.clone();
    for _ in 0..p.stages.len() {
        match p.stages[..stage.index].iter().find(|s| s.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&base))) {
            Some(s) => base = s.base.clone(),
            None => break,
        }
    }
    base
}

fn secrets(o: &mut Out<'_>) {
    let p = o.p;
    for ins in &p.instructions {
        let decls: Vec<(String, Option<String>)> = match ins.keyword.as_str() {
            "ARG" => arg_decls(&ins.args),
            "ENV" => env_decls(&ins.args).into_iter().map(|(k, v)| (k, Some(v))).collect(),
            _ => continue,
        };
        for (name, value) in decls {
            if !secret_like(&name) {
                continue;
            }
            let literal = value.as_deref().is_some_and(|v| !v.is_empty() && !v.starts_with('$'));
            let id = name.to_ascii_lowercase().replace('_', "-");
            o.at(
                &SECRET_IN_ENV,
                ins,
                text(
                    format!("{name} looks like a secret in {}", ins.keyword),
                    if ins.keyword == "ENV" {
                        "ENV values are saved in the image's configuration, so anyone who can pull the image can read them with docker inspect."
                    } else {
                        "Build argument values are recorded in the image's history, so anyone who can pull the image can read them with docker history."
                    },
                    if literal {
                        "Remove the value from the Dockerfile and pass it as a build secret, which is never saved in the image."
                    } else {
                        "Pass it as a build secret, which is never saved in the image."
                    },
                    Some(format!("RUN --mount=type=secret,id={id},env={name} \\\n    <command that needs it>\n\n# docker build --secret id={id},env={name} .")),
                ),
                Vec::new(),
            );
        }
    }
}

fn runs_checks(o: &mut Out<'_>) {
    let p = o.p;
    for stage in &p.stages {
        let is_final = p.final_stage().is_some_and(|f| f.index == stage.index);
        let mut run_streak: Vec<&Instruction> = Vec::new();
        for ins in p.stage_instructions(stage) {
            if ins.keyword == "RUN" {
                run_streak.push(ins);
            } else if !matches!(ins.keyword.as_str(), "FROM") {
                flush_streak(o, &run_streak);
                run_streak.clear();
            }
            if ins.keyword == "ADD" {
                add_checks(o, ins);
            }
            if ins.keyword != "RUN" {
                continue;
            }
            let cmds = commands(ins);
            let all = ins.command_text();
            if PIPED.is_match(&all) {
                o.at(
                    &PIPE_TO_SHELL,
                    ins,
                    text(
                        "A downloaded script runs without being checked",
                        "Piping curl or wget into a shell runs whatever the server sends at build time. A compromised or changed script ends up in your image unnoticed.",
                        "Download the script to a file, check its SHA-256 against a known value, then run it.",
                        Some("RUN curl -fsSLo /tmp/install.sh https://example.com/install.sh \\\n    && echo \"<sha256>  /tmp/install.sh\" | sha256sum -c - \\\n    && sh /tmp/install.sh && rm /tmp/install.sh".into()),
                    ),
                    Vec::new(),
                );
            }
            if has_word(ins, "sudo") {
                o.at(&SUDO, ins, text("RUN uses sudo", "RUN already runs as the current USER, and as root before any USER. sudo adds a setuid binary to the image and can behave unpredictably without a terminal.", "Drop sudo. Run the step before switching USER, or switch to root for it and back afterwards.", None), replace_in(p, ins, "sudo ", ""));
            }
            if cmds.iter().any(|c| c.starts_with("chmod") && c.split_whitespace().any(|w| w == "777" || w == "-R777" || w == "a+rwx" || w == "0777")) {
                o.at(&CHMOD_777, ins, text("Files are made writable by everyone", "chmod 777 lets any user in the container change those files, including code that runs. A process that's broken into can rewrite your app.", "Give ownership to the user that needs it (COPY --chown or chown), with 755 for folders and 644 for files.", None), Vec::new());
            }
            if cmds.iter().any(|c| runs(c, "apt-get", &["upgrade", "dist-upgrade"]) || runs(c, "apt", &["upgrade", "full-upgrade"])) {
                o.at(&APT_UPGRADE, ins, text("The build upgrades every package", "apt-get upgrade makes the image depend on whatever was current at build time, so two builds of the same Dockerfile can differ. A newer base image tag gets you the same fixes in a reproducible way.", "Use a newer base image tag instead, or install specific package versions.", None), Vec::new());
            }
            apt_checks(o, ins, &cmds);
            if cmds.iter().any(|c| runs(c, "apk", &["add"]))
                && !all.contains("--no-cache")
                && !all.contains("/var/cache/apk")
                && !has_cache_mount(ins, "/var/cache/apk")
            {
                o.at(
                    &APK_CACHE,
                    ins,
                    text(
                        "apk keeps its package index in the image",
                        "Without --no-cache, apk add leaves its index in /var/cache/apk, a layer of files that are no use at runtime.",
                        "Add --no-cache.",
                        Some("RUN apk add --no-cache <packages>".into()),
                    ),
                    replace_in(p, ins, "apk add", "apk add --no-cache"),
                );
            }
            let pip = cmds.iter().find(|c| (runs(c, "pip", &["install"]) || runs(c, "pip3", &["install"])) && !c.contains("--no-cache-dir"));
            if let Some(pip) = pip
                && !has_cache_mount(ins, "pip")
                && !stage_env(p, stage, "PIP_NO_CACHE_DIR")
            {
                let tool = if pip.split_whitespace().any(|w| w == "pip3" || w.ends_with("/pip3")) { "pip3 install" } else { "pip install" };
                o.at(
                    &PIP_CACHE,
                    ins,
                    text(
                        "pip keeps its download cache in the image",
                        "pip install saves every downloaded package in its cache folder, which stays in the layer.",
                        "Add --no-cache-dir, or use a cache mount.",
                        Some(format!("RUN {tool} --no-cache-dir -r requirements.txt")),
                    ),
                    replace_in(p, ins, tool, &format!("{tool} --no-cache-dir")),
                );
            }
            let yum = cmds.iter().find_map(|c| ["yum", "dnf", "microdnf"].into_iter().find(|t| runs(c, t, &["install"])));
            if let Some(tool) = yum
                && !all.contains("clean all")
                && !has_cache_mount(ins, "/var/cache")
            {
                o.at(
                    &YUM_CLEAN,
                    ins,
                    text(
                        format!("{tool} keeps its cache in the image"),
                        format!("{tool} install leaves downloaded packages and metadata in /var/cache, a layer of files that are no use at runtime."),
                        format!("Run {tool} clean all in the same RUN."),
                        None,
                    ),
                    append_command(p, ins, &format!("{tool} clean all")),
                );
            }
            cache_mounts(o, ins, &cmds);
            if is_final {
                dev_dependencies(o, stage, ins, &cmds);
            }
        }
        flush_streak(o, &run_streak);
    }
}

fn stage_env(p: &Parsed, stage: &Stage, name: &str) -> bool {
    p.stage_instructions(stage).any(|i| i.keyword == "ENV" && env_decls(&i.args).iter().any(|(k, _)| k == name))
}

fn flush_streak(o: &mut Out<'_>, streak: &[&Instruction]) {
    if streak.len() < 4 {
        return;
    }
    let first = streak[0];
    let last = streak[streak.len() - 1];
    o.push(
        &MANY_RUNS,
        Some(first),
        (first.line, last.end_line),
        text(
            format!("{} RUN instructions in a row", streak.len()),
            "Each RUN makes a layer. Files a later RUN deletes are still stored in the earlier layer, and many small layers make pulls slower.",
            "Join steps that belong together into one RUN with &&, especially installs and their cleanup.",
            None,
        ),
        Vec::new(),
    );
}

fn add_checks(o: &mut Out<'_>, ins: &Instruction) {
    let p = o.p;
    if ins.heredocs.len() == ins.args.matches("<<").count() && !ins.heredocs.is_empty() {
        return;
    }
    let parts: Vec<String> = match &ins.json {
        Some(w) => w.clone(),
        None => ins.args.split_whitespace().map(str::to_string).collect(),
    };
    if parts.len() < 2 {
        return;
    }
    let sources = &parts[..parts.len() - 1];
    let remote = sources.iter().any(|s| s.starts_with("http://") || s.starts_with("https://"));
    if remote {
        if ins.flag("checksum").is_none() {
            o.at(
                &ADD_URL,
                ins,
                text(
                    "ADD downloads a file without checking it",
                    "ADD fetches the URL at build time and trusts whatever comes back. If the file changes or the server is compromised, the image changes with it.",
                    "Add --checksum=sha256:<hash> (BuildKit), or download with curl and check the hash in a RUN.",
                    Some(format!("ADD --checksum=sha256:<hash> {}", parts.join(" "))),
                ),
                Vec::new(),
            );
        }
        return;
    }
    let archive =
        |s: &str| [".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tbz2", ".tar.xz", ".txz", ".tar.zst"].iter().any(|ext| s.to_ascii_lowercase().ends_with(ext));
    if sources.iter().any(|s| archive(s) || s.starts_with("git@") || s.ends_with(".git") || s.starts_with('$')) {
        return;
    }
    let mut edits = replace_in(p, ins, &format!("{} ", ins.written), "COPY ");
    if edits.first().is_some_and(|e| e.start != ins.line) {
        edits.clear();
    }
    o.at(
        &ADD_LOCAL,
        ins,
        text(
            "ADD copies local files: use COPY",
            "ADD also unpacks archives and downloads URLs, so readers have to check which one it does. COPY does only what it says.",
            "Use COPY for local files and folders.",
            None,
        ),
        edits,
    );
}

fn apt_checks(o: &mut Out<'_>, ins: &Instruction, cmds: &[String]) {
    let p = o.p;
    let all = ins.command_text();
    let installs: Vec<&String> = cmds.iter().filter(|c| runs(c, "apt-get", &["install"]) || runs(c, "apt", &["install"])).collect();
    let updates = cmds.iter().any(|c| runs(c, "apt-get", &["update"]) || runs(c, "apt", &["update"]));
    if updates && installs.is_empty() {
        o.at(
            &APT_UPDATE_ALONE,
            ins,
            text(
                "apt-get update runs on its own",
                "Docker caches this layer. Later builds reuse the old package lists while the install in the next RUN changes, so it can fail or install stale versions.",
                "Run apt-get update and apt-get install in the same RUN.",
                Some("RUN apt-get update \\\n    && apt-get install -y --no-install-recommends <packages> \\\n    && rm -rf /var/lib/apt/lists/*".into()),
            ),
            Vec::new(),
        );
    }
    for install in &installs {
        let tool = if install.split_whitespace().any(|w| w == "apt-get" || w.ends_with("/apt-get")) { "apt-get" } else { "apt" };
        let w: Vec<&str> = install.split_whitespace().collect();
        let yes = w.iter().any(|x| {
            matches!(*x, "-y" | "--yes" | "--assume-yes" | "-qy" | "-yq" | "-qqy" | "-yqq") || (x.starts_with('-') && !x.starts_with("--") && x.contains('y'))
        });
        if !yes {
            o.at(
                &APT_NO_YES,
                ins,
                text(
                    format!("{tool} install asks for confirmation"),
                    "Builds have no terminal, so when apt needs to install more than you listed, it stops at its prompt and the step fails.",
                    "Add -y.",
                    None,
                ),
                replace_in(p, ins, &format!("{tool} install"), &format!("{tool} install -y")),
            );
        }
        if !install.contains("--no-install-recommends") && !all.contains("APT::Install-Recommends") {
            o.at(
                &APT_RECOMMENDS,
                ins,
                text(
                    format!("{tool} installs recommended packages too"),
                    "By default apt also installs every recommended package, often tens of megabytes your app never uses.",
                    "Add --no-install-recommends and list what you need.",
                    None,
                ),
                replace_in(p, ins, &format!("{tool} install"), &format!("{tool} install --no-install-recommends")),
            );
        }
    }
    if !installs.is_empty() && !all.contains("/var/lib/apt/lists") && !has_cache_mount(ins, "/var/lib/apt") {
        o.at(
            &APT_LISTS,
            ins,
            text(
                "apt's package lists stay in the image",
                "apt-get update downloads package lists into /var/lib/apt/lists. Unless the same RUN removes them, they're stored in the layer for good.",
                "Remove them at the end of the same RUN.",
                Some("&& rm -rf /var/lib/apt/lists/*".into()),
            ),
            append_command(p, ins, "rm -rf /var/lib/apt/lists/*"),
        );
    }
}

/// Package managers that cache downloads, the cache folder to mount, and an example.
const CACHES: [(&str, &[&str], &str); 7] = [
    ("npm", &["ci", "install"], "--mount=type=cache,target=/root/.npm"),
    ("pnpm", &["install"], "--mount=type=cache,target=/root/.local/share/pnpm/store"),
    ("yarn", &["install"], "--mount=type=cache,target=/usr/local/share/.cache/yarn"),
    ("pip", &["install"], "--mount=type=cache,target=/root/.cache/pip"),
    ("go", &["build", "mod"], "--mount=type=cache,target=/root/.cache/go-build --mount=type=cache,target=/go/pkg/mod"),
    ("cargo", &["build", "fetch"], "--mount=type=cache,target=/usr/local/cargo/registry"),
    ("dotnet", &["restore", "publish"], "--mount=type=cache,target=/root/.nuget/packages"),
];

fn cache_mounts(o: &mut Out<'_>, ins: &Instruction, cmds: &[String]) {
    if ins.flags.iter().any(|f| f.name == "mount" && f.value.as_deref().is_some_and(|v| v.contains("type=cache"))) {
        return;
    }
    for (tool, subs, mount) in CACHES {
        if cmds.iter().any(|c| runs(c, tool, subs)) {
            o.at(
                &CACHE_MOUNT,
                ins,
                text(
                    format!("{tool} downloads everything again on each rebuild"),
                    "When this layer rebuilds, the package manager starts with an empty cache. A BuildKit cache mount keeps its downloads between builds without putting them in the image.",
                    "Add a cache mount for its download folder.",
                    Some(format!("RUN {mount} \\\n    {}", ins.squashed())),
                ),
                Vec::new(),
            );
            return;
        }
    }
}

fn dev_dependencies(o: &mut Out<'_>, stage: &Stage, ins: &Instruction, cmds: &[String]) {
    let p = o.p;
    let Some(npm) = cmds.iter().find(|c| runs(c, "npm", &["ci", "install"])) else { return };
    if npm.contains("--omit=dev") || npm.contains("--production") || npm.contains("--only=prod") || stage_env(p, stage, "NODE_ENV") {
        return;
    }
    let builds_later = p
        .stage_instructions(stage)
        .filter(|i| i.line > ins.line)
        .any(|i| i.keyword == "RUN" && (i.command_text().contains("run build") || i.command_text().contains("tsc")));
    if builds_later {
        return;
    }
    o.at(
        &DEV_DEPENDENCIES,
        ins,
        text(
            "The final image installs dev dependencies",
            "npm ci and npm install include devDependencies (test runners, bundlers, type definitions) unless told otherwise, and the final image ships them.",
            "Install production dependencies only, or build in an earlier stage and copy the output.",
            Some("RUN npm ci --omit=dev".into()),
        ),
        Vec::new(),
    );
}

/// Dependency installs, the manifest files they read, and a snippet that copies those first.
const INSTALLS: [(&str, &[&str], &str); 10] = [
    ("npm", &["ci", "install"], "COPY package.json package-lock.json ./\nRUN npm ci\nCOPY . ."),
    ("pnpm", &["install"], "COPY package.json pnpm-lock.yaml ./\nRUN pnpm install --frozen-lockfile\nCOPY . ."),
    ("yarn", &["install"], "COPY package.json yarn.lock ./\nRUN yarn install --frozen-lockfile\nCOPY . ."),
    ("pip", &["install"], "COPY requirements.txt ./\nRUN pip install --no-cache-dir -r requirements.txt\nCOPY . ."),
    ("poetry", &["install"], "COPY pyproject.toml poetry.lock ./\nRUN poetry install --no-root\nCOPY . ."),
    ("uv", &["sync", "pip"], "COPY pyproject.toml uv.lock ./\nRUN uv sync --frozen --no-install-project\nCOPY . ."),
    ("dotnet", &["restore"], "COPY *.csproj ./\nRUN dotnet restore\nCOPY . ."),
    ("go", &["mod"], "COPY go.mod go.sum ./\nRUN go mod download\nCOPY . ."),
    ("bundle", &["install"], "COPY Gemfile Gemfile.lock ./\nRUN bundle install\nCOPY . ."),
    ("composer", &["install"], "COPY composer.json composer.lock ./\nRUN composer install --no-dev\nCOPY . ."),
];

fn copies_everything(ins: &Instruction) -> bool {
    if !matches!(ins.keyword.as_str(), "COPY" | "ADD") || ins.flag("from").is_some() {
        return false;
    }
    let parts: Vec<String> = match &ins.json {
        Some(w) => w.clone(),
        None => ins.args.split_whitespace().map(str::to_string).collect(),
    };
    parts.len() >= 2 && parts[..parts.len() - 1].iter().any(|s| s == "." || s == "./")
}

fn layer_order(o: &mut Out<'_>) {
    let p = o.p;
    for stage in &p.stages {
        let mut copied_all: Option<&Instruction> = None;
        for ins in p.stage_instructions(stage) {
            if copies_everything(ins) && copied_all.is_none() {
                copied_all = Some(ins);
            }
            let Some(copy) = copied_all else { continue };
            if ins.keyword != "RUN" {
                continue;
            }
            let cmds = commands(ins);
            if let Some((tool, _, snippet)) =
                INSTALLS.iter().find(|(tool, subs, _)| cmds.iter().any(|c| runs(c, tool, subs)) && !(*tool == "go" && !ins.command_text().contains("download")))
            {
                o.at(
                    &COPY_BEFORE_INSTALL,
                    copy,
                    text(
                        format!("Any code change reinstalls every {tool} dependency"),
                        format!("This COPY brings in the whole folder before the {tool} install on line {}. Docker reruns every step after a COPY whose files changed, so editing one source file reinstalls every dependency.", ins.line),
                        "Copy only the dependency manifests, install, then copy the rest.",
                        Some((*snippet).to_string()),
                    ),
                    Vec::new(),
                );
                break;
            }
        }
    }
}

fn dockerignore(o: &mut Out<'_>, ctx: &ContextFacts) {
    let p = o.p;
    let Some(copy) = p.instructions.iter().find(|i| copies_everything(i)) else { return };
    let missing: Vec<&super::context::Found> = ctx.found.iter().filter(|f| !f.ignored).collect();
    let entry = |f: &super::context::Found| {
        if f.name == ".env" {
            ".env*\n!.env.example".to_string()
        } else if f.path.contains('/') {
            format!("**/{}", f.name)
        } else {
            f.name.to_string()
        }
    };
    let mut lines: Vec<String> = Vec::new();
    for f in &missing {
        for l in entry(f).lines() {
            if !lines.iter().any(|x| x == l) {
                lines.push(l.to_string());
            }
        }
    }
    match &ctx.ignore {
        None => {
            if ctx.folder.is_none() {
                return;
            }
            let mut body = vec![".git".to_string()];
            for l in lines {
                if !body.contains(&l) {
                    body.push(l);
                }
            }
            for extra in ["Dockerfile*", ".dockerignore"] {
                body.push(extra.to_string());
            }
            o.at(
                &NO_DOCKERIGNORE,
                copy,
                text(
                    "There's no .dockerignore",
                    "COPY . sends the whole folder to the engine as the build context. Without a .dockerignore that includes the repository's history, installed packages, local build output and .env files, which slows every build, busts the cache and can put secrets in the image.",
                    "Create a .dockerignore next to the Dockerfile.",
                    Some(body.join("\n")),
                ),
                vec![Edit { target: Target::Ignore, start: 1, end: 0, text: body }],
            );
        }
        Some(_) if !lines.is_empty() => {
            let names: Vec<String> = missing.iter().map(|f| f.path.clone()).collect();
            o.at(
                &DOCKERIGNORE_GAPS,
                copy,
                text(
                    format!("The build context includes {}", names.join(", ")),
                    "COPY . sends these to the engine and into the image: they slow every build, change on every local install or build, and .env files can hold secrets.",
                    "Add them to .dockerignore.",
                    Some(lines.join("\n")),
                ),
                vec![Edit { target: Target::Ignore, start: usize::MAX, end: usize::MAX - 1, text: lines }],
            );
        }
        Some(_) => {}
    }
}

/// Families whose image is a compiler or SDK, so a final stage built on it ships the toolchain.
const SDK_IMAGES: [&str; 9] = ["golang", "rust", "maven", "gradle", "gcc", "/dotnet/sdk", "openjdk", "eclipse-temurin", "mcr.microsoft.com/dotnet/sdk"];

fn sdk_in_final(o: &mut Out<'_>) {
    let p = o.p;
    let Some(stage) = p.final_stage() else { return };
    let base = resolve_base(p, stage);
    let (name, tag, _) = image_name(&base);
    let short = name.rsplit('/').next().unwrap_or(name);
    let tag = tag.unwrap_or("");
    let jdk = matches!(short, "openjdk" | "eclipse-temurin") && (tag.contains("jdk") || short == "openjdk");
    let sdk = SDK_IMAGES.iter().any(|s| if s.contains('/') { name.contains(s) } else { short == *s && !matches!(*s, "openjdk" | "eclipse-temurin") }) || jdk;
    let tools = p.stage_instructions(stage).filter(|i| i.keyword == "RUN").find(|i| {
        commands(i).iter().any(|c| {
            let installing = runs(c, "apt-get", &["install"])
                || runs(c, "apt", &["install"])
                || runs(c, "apk", &["add"])
                || runs(c, "dnf", &["install"])
                || runs(c, "yum", &["install"]);
            installing && c.split_whitespace().any(|w| matches!(w, "build-essential" | "gcc" | "g++" | "make" | "golang" | "build-base"))
        })
    });
    if !sdk && tools.is_none() {
        return;
    }
    let from = &p.instructions[stage.instructions[0]];
    let at = tools.filter(|_| !sdk).unwrap_or(from);
    let snippet = multi_stage_snippet(short);
    o.at(
        &SDK_IN_FINAL,
        at,
        text(
            if sdk { format!("The final image is built on {short}, a build image") } else { "The final image installs compilers".to_string() },
            "Compilers, SDKs and build headers are only needed to build. Shipping them makes the image several times larger and gives anyone who gets in a full toolchain.",
            "Build in one stage and copy only what runs into a small runtime image.",
            Some(snippet),
        ),
        Vec::new(),
    );
}

fn multi_stage_snippet(family: &str) -> String {
    match family {
        "golang" => "FROM golang:1.27 AS build\nWORKDIR /src\nCOPY go.mod go.sum ./\nRUN go mod download\nCOPY . .\nRUN CGO_ENABLED=0 go build -o /out/app .\n\nFROM gcr.io/distroless/static-debian13:nonroot\nCOPY --from=build /out/app /app\nENTRYPOINT [\"/app\"]",
        "rust" => "FROM rust:1 AS build\nWORKDIR /src\nCOPY . .\nRUN cargo build --release\n\nFROM gcr.io/distroless/cc-debian13:nonroot\nCOPY --from=build /src/target/release/app /app\nENTRYPOINT [\"/app\"]",
        "sdk" => "FROM mcr.microsoft.com/dotnet/sdk:10.0 AS build\nWORKDIR /src\nCOPY *.csproj ./\nRUN dotnet restore\nCOPY . .\nRUN dotnet publish -c Release -o /out\n\nFROM mcr.microsoft.com/dotnet/aspnet:10.0\nCOPY --from=build /out /app\nWORKDIR /app\nUSER $APP_UID\nENTRYPOINT [\"dotnet\", \"App.dll\"]",
        "maven" | "gradle" | "openjdk" | "eclipse-temurin" => "FROM maven:3-eclipse-temurin-21 AS build\nWORKDIR /src\nCOPY pom.xml ./\nRUN mvn -q dependency:go-offline\nCOPY . .\nRUN mvn -q package -DskipTests\n\nFROM eclipse-temurin:21-jre\nCOPY --from=build /src/target/app.jar /app.jar\nENTRYPOINT [\"java\", \"-jar\", \"/app.jar\"]",
        _ => "FROM <build image> AS build\nWORKDIR /src\nCOPY . .\nRUN <build command>\n\nFROM <runtime image>\nCOPY --from=build /src/out /app\nENTRYPOINT [\"/app/<program>\"]",
    }
    .to_string()
}

fn bases(o: &mut Out<'_>) {
    let p = o.p;
    for (n, stage) in p.stages.iter().enumerate() {
        let base = &stage.base;
        if base.is_empty() || base == "scratch" || base.contains('$') || is_stage_ref(p, base, n) {
            continue;
        }
        let from = &p.instructions[stage.instructions[0]];
        let (name, tag, digest) = image_name(base);
        if digest {
            continue;
        }
        match tag {
            None | Some("latest") => o.at(
                &LATEST_TAG,
                from,
                text(
                    format!("{name} isn't pinned to a version"),
                    if tag.is_none() { "Without a tag Docker uses :latest, which moves whenever the publisher releases. Two builds a week apart can get different operating systems or runtimes." } else { ":latest moves whenever the publisher releases. Two builds a week apart can get different operating systems or runtimes." },
                    "Use a version tag, such as the major version you test against.",
                    None,
                ),
                Vec::new(),
            ),
            Some(_) => o.at(
                &UNPINNED,
                from,
                text(
                    format!("{base} can change under the same tag"),
                    "Publishers rebuild tags for security fixes, so the same tag can give you a different image later. Pinning the digest makes builds repeatable; a tool such as Dependabot or Renovate keeps it current.",
                    "Pin the digest after the tag when you need repeatable builds.",
                    Some(format!("FROM {base}@sha256:<digest>")),
                ),
                Vec::new(),
            ),
        }
    }
}

// ───────────── Secrets, keys and certificates ─────────────

/// Credentials with a shape of their own, each with what it is. The word boundaries are ASCII ones,
/// which keep every pattern on the regex crate's fast engines.
const TOKEN_PATTERNS: [(&str, &str); 6] = [
    (r"(?-u:\b)(?:AKIA|ASIA)[0-9A-Z]{16}(?-u:\b)", "An AWS access key ID"),
    (r"(?-u:\b)(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36,255}(?-u:\b)", "A GitHub token"),
    (r"(?-u:\b)github_pat_[A-Za-z0-9_]{22,255}(?-u:\b)", "A GitHub token"),
    (r"(?-u:\b)glpat-[A-Za-z0-9_\-]{20,}", "A GitLab token"),
    (r"(?-u:\b)xox[abprs]-[A-Za-z0-9\-]{10,}", "A Slack token"),
    (r"(?-u:\b)npm_[A-Za-z0-9]{36}(?-u:\b)", "An npm token"),
];

const PRIVATE_KEY_PATTERN: &str = r"-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----";

static TOKENS: std::sync::LazyLock<Vec<(regex::Regex, &'static str)>> =
    std::sync::LazyLock::new(|| TOKEN_PATTERNS.iter().map(|(pattern, what)| (regex::Regex::new(pattern).expect("credential pattern"), *what)).collect());

static PRIVATE_KEY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(PRIVATE_KEY_PATTERN).expect("private key pattern"));

/// Every shaped credential at once, so a line without one costs a single pass.
static ANY_CREDENTIAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    let all: Vec<&str> = TOKEN_PATTERNS.iter().map(|(pattern, _)| *pattern).chain([PRIVATE_KEY_PATTERN]).collect();
    regex::Regex::new(&all.join("|")).expect("credential patterns")
});

/// `scheme://user:password@host`.
static URL_PASSWORD: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r#"(?-u:\b)[A-Za-z][A-Za-z0-9+.\-]*://([^\s/:@'"]+):([^\s/@'"]+)@"#).expect("URL password pattern"));

/// Passwords in examples, which aren't anyone's.
fn placeholder(value: &str) -> bool {
    let v = value.trim_matches(|c| c == '<' || c == '>' || c == '{' || c == '}').to_ascii_lowercase();
    v.contains('$')
        || v.chars().all(|c| c == '*' || c == 'x' || c == '.')
        || matches!(v.as_str(), "password" | "pass" | "passwd" | "secret" | "token" | "changeme" | "pwd")
}

/// A token's own prefix, then stars: `ghp_****`, `AKIA****`.
fn masked(token: &str) -> String {
    let keep = if token.starts_with("github_pat_") { 11 } else { token.find(['_', '-']).map_or(4, |i| i + 1) };
    format!("{}****", &token[..keep.min(token.len())])
}

/// The credential a line holds, as what it is and how to show it.
fn credential_in(line: &str) -> Option<(&'static str, String)> {
    if ANY_CREDENTIAL.is_match(line) {
        if PRIVATE_KEY.is_match(line) {
            return Some(("A private key", "a private key".into()));
        }
        for (pattern, what) in TOKENS.iter() {
            if let Some(m) = pattern.find(line) {
                return Some((*what, masked(m.as_str())));
            }
        }
    }
    if !(line.contains("://") && line.contains('@')) {
        return None;
    }
    let c = URL_PASSWORD.captures_iter(line).find(|c| !placeholder(&c[2]))?;
    Some(("A password in a URL", format!("{}:****@", &c[1])))
}

/// `docker login -p secret`, `podman login --password=secret`, `helm registry login -p secret`:
/// the password as the command was given it, masked.
fn login_password(cmd: &str) -> Option<String> {
    let w: Vec<&str> = cmd.split_whitespace().collect();
    let login = w.iter().position(|x| *x == "login")?;
    let tool = w[..login].iter().find(|x| !x.contains('='))?;
    let tool = tool.rsplit('/').next().unwrap_or(tool);
    if !matches!(tool, "docker" | "podman" | "buildah" | "skopeo" | "nerdctl" | "helm" | "oras" | "crane" | "regctl") {
        return None;
    }
    let mut args = w[login + 1..].iter();
    while let Some(a) = args.next() {
        let value = match *a {
            "-p" | "--password" => args.next().copied(),
            _ => a.strip_prefix("--password=").or_else(|| a.strip_prefix("-p").filter(|v| !v.is_empty() && !v.starts_with('-'))),
        };
        if value.map(|v| v.trim_matches(|c| c == '"' || c == '\'')).is_some_and(|v| !v.is_empty() && !placeholder(v)) {
            return Some(format!("{tool} login -p ****"));
        }
    }
    None
}

fn secrets_in_source(o: &mut Out<'_>) {
    let p = o.p;
    let source_tail =
        "Revoke it with whoever issued it, since it has already been shared, then pass a new one to the build as a secret, which is never saved in the image.";
    for (i, line) in p.lines.iter().enumerate() {
        let n = i + 1;
        let Some((what, shown)) = credential_in(line) else { continue };
        let ins = p.instructions.iter().find(|ins| ins.line <= n && n <= ins.end_line);
        let end = if what == "A private key" { p.lines[i..].iter().position(|l| l.contains("-----END")).map_or(n, |k| n + k) } else { n };
        let saved = match ins.map(|i| i.keyword.as_str()) {
            None => "It's in a comment, so it isn't built into the image, but anyone who can read the Dockerfile or its repository can use it.",
            Some("RUN" | "ARG" | "ENV" | "LABEL" | "ADD" | "COPY" | "FROM" | "ONBUILD") => {
                "Anyone who can read the Dockerfile or its repository can use it, and the image's history keeps it too."
            }
            Some(_) => "Anyone who can read the Dockerfile or its repository can use it.",
        };
        o.push(
            &SECRET_IN_SOURCE,
            ins,
            (n, end),
            text(
                format!("{what} is written in the Dockerfile"),
                format!("Line {n} holds {shown}. {saved}"),
                source_tail,
                Some("RUN --mount=type=secret,id=token,env=TOKEN \\\n    <command that needs it>\n\n# docker build --secret id=token,env=TOKEN .".into()),
            ),
            Vec::new(),
        );
    }
    for ins in p.instructions.iter().filter(|i| i.keyword == "RUN" && mentions_any(i, &["login"])) {
        if let Some(shown) = commands(ins).iter().find_map(|c| login_password(c)) {
            o.at(
                &SECRET_IN_SOURCE,
                ins,
                text(
                    "A password is passed to a login command",
                    format!("This RUN signs in with {shown}. Anyone who can read the Dockerfile or its repository can use the password, and the image's history keeps it too."),
                    source_tail,
                    Some("RUN --mount=type=secret,id=registry_password \\\n    docker login --username <user> --password-stdin <registry> < /run/secrets/registry_password".into()),
                ),
                Vec::new(),
            );
        }
    }
}

/// Why a download skips its checks, and how to put them back.
struct Insecure {
    title: &'static str,
    detail: &'static str,
    fix: &'static str,
    snippet: Option<&'static str>,
    /// The flag to take out, as written, when taking it out is the whole fix.
    remove: Option<&'static str>,
}

const CA_SNIPPET: &str = "COPY company-ca.crt /usr/local/share/ca-certificates/\nRUN update-ca-certificates";

fn short_flags(word: &str, flag: char) -> bool {
    word.strip_prefix('-').is_some_and(|f| !f.starts_with('-') && !f.is_empty() && f.chars().all(|c| c.is_ascii_alphabetic()) && f.contains(flag))
}

/// Hosts a plain-HTTP download can safely come from: this machine.
fn loopback(host: &str) -> bool {
    host == "localhost" || host.starts_with("127.") || host.starts_with("[::1]")
}

static HTTP_URL: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r#"(?-u:\b)http://([^/\s:'"]+)"#).expect("http URL pattern"));

/// Whether a RUN runs what it downloaded: piped to a shell, made executable, run by path, or installed as a package.
fn runs_download(all: &str, cmds: &[String]) -> bool {
    PIPED.is_match(all)
        || cmds.iter().any(|c| {
            let w: Vec<&str> = c.split_whitespace().collect();
            let first = w.first().copied().unwrap_or("");
            (matches!(first, "sh" | "bash" | "dash" | "zsh" | "python" | "python3" | "perl" | "ruby" | "node") && w.get(1).is_some_and(|a| !a.starts_with('-')))
                || first.starts_with("./")
                || c.contains("chmod +x")
                || ((runs(c, "dpkg", &[]) || runs(c, "rpm", &[])) && w.iter().any(|x| short_flags(x, 'i')))
        })
}

fn insecure_run(ins: &Instruction) -> Option<Insecure> {
    if !mentions_any(ins, &["curl", "wget", "--trusted-host", "strict-ssl", "sslverify"]) {
        return None;
    }
    let cmds = commands(ins);
    for c in &cmds {
        let w: Vec<&str> = c.split_whitespace().collect();
        let lower = c.to_ascii_lowercase();
        if runs(c, "curl", &[]) && w.iter().any(|x| *x == "--insecure" || short_flags(x, 'k')) {
            return Some(Insecure {
                title: "curl skips the certificate check",
                detail: "With -k (--insecure), curl accepts any certificate, so anyone between the builder and the server can send a different file, and the build uses it.",
                fix: "Remove -k. If the server's certificate comes from your own certificate authority, add that authority to the image instead.",
                snippet: Some(CA_SNIPPET),
                remove: w.iter().find(|x| **x == "-k" || **x == "--insecure").map(|x| if *x == "-k" { " -k" } else { " --insecure" }),
            });
        }
        if runs(c, "wget", &[]) && w.contains(&"--no-check-certificate") {
            return Some(Insecure {
                title: "wget skips the certificate check",
                detail: "With --no-check-certificate, wget accepts any certificate, so anyone between the builder and the server can send a different file, and the build uses it.",
                fix: "Remove --no-check-certificate. If the server's certificate comes from your own certificate authority, add that authority to the image instead.",
                snippet: Some(CA_SNIPPET),
                remove: Some(" --no-check-certificate"),
            });
        }
        if w.iter().any(|x| *x == "--trusted-host" || x.starts_with("--trusted-host="))
            && (runs(c, "pip", &[]) || runs(c, "pip3", &[]) || lower.contains("-m pip"))
        {
            return Some(Insecure {
                title: "pip installs from a host without checking it",
                detail: "--trusted-host turns off certificate checks for that host, so anyone between the builder and the index can swap a package.",
                fix: "Remove --trusted-host, and give pip the index's certificate authority with --cert or PIP_CERT.",
                snippet: Some(
                    "RUN --mount=type=secret,id=ca,target=/etc/ssl/company-ca.pem \\\n    pip install --cert /etc/ssl/company-ca.pem -r requirements.txt",
                ),
                remove: None,
            });
        }
        if lower.contains("strict-ssl false") || lower.contains("strict-ssl=false") {
            return Some(Insecure {
                title: "npm's certificate checks are turned off",
                detail: "strict-ssl false lets npm accept any certificate from the registry, so anyone between the builder and the registry can swap a package.",
                fix: "Remove it. For a registry with its own certificate authority, point npm at that authority with cafile.",
                snippet: Some("RUN npm config set cafile /usr/local/share/ca-certificates/company-ca.crt"),
                remove: None,
            });
        }
        if lower.contains("http.sslverify=false") || lower.contains("http.sslverify false") {
            return Some(Insecure {
                title: "git's certificate checks are turned off",
                detail: "http.sslVerify=false lets git accept any server certificate, so anyone between the builder and the server can send different code.",
                fix: "Remove it. For a server with its own certificate authority, give git that authority with http.sslCAInfo.",
                snippet: Some("RUN git config --global http.sslCAInfo /usr/local/share/ca-certificates/company-ca.crt"),
                remove: None,
            });
        }
    }
    let all = ins.command_text();
    let fetches_http = cmds.iter().any(|c| (runs(c, "curl", &[]) || runs(c, "wget", &[])) && HTTP_URL.captures_iter(c).any(|m| !loopback(&m[1])));
    if fetches_http && runs_download(&all, &cmds) {
        return Some(Insecure {
            title: "A download over plain HTTP runs in the build",
            detail: "http:// has no encryption and no certificate, so anyone on the network path can change what's downloaded, and the build runs whatever arrives.",
            fix: "Download over https://, and check the file's SHA-256 against a known value before running it.",
            snippet: Some(
                "RUN curl -fsSLo /tmp/install.sh https://example.com/install.sh \\\n    && echo \"<sha256>  /tmp/install.sh\" | sha256sum -c - \\\n    && sh /tmp/install.sh && rm /tmp/install.sh",
            ),
            remove: None,
        });
    }
    None
}

/// Variables that turn certificate checks off for everything that runs after them.
const INSECURE_VARIABLES: [&str; 4] = ["NODE_TLS_REJECT_UNAUTHORIZED", "PYTHONHTTPSVERIFY", "NPM_CONFIG_STRICT_SSL", "GIT_SSL_NO_VERIFY"];

/// Whether an instruction's text, heredocs included, holds any of `words` (lowercase) in any case:
/// a cheap look before parsing its commands, which most instructions never need.
fn mentions_any(ins: &Instruction, words: &[&str]) -> bool {
    std::iter::once(ins.args.as_str()).chain(ins.heredocs.iter().map(|h| h.body.as_str())).any(|text| {
        let lower = text.to_ascii_lowercase();
        words.iter().any(|w| lower.contains(w))
    })
}

/// What one of `INSECURE_VARIABLES` set to `value` does.
fn insecure_env(name: &str, value: &str) -> Option<Insecure> {
    let off = |v: &str| matches!(v.trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off");
    let on = |v: &str| matches!(v.trim_matches(|c| c == '"' || c == '\'').to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on");
    match name {
        "NODE_TLS_REJECT_UNAUTHORIZED" if off(value) => Some(Insecure {
            title: "Node.js accepts any certificate",
            detail: "NODE_TLS_REJECT_UNAUTHORIZED=0 turns off certificate checks for every HTTPS request Node.js makes, in the build and in containers made from the image.",
            fix: "Remove it. Give Node.js your certificate authority with NODE_EXTRA_CA_CERTS instead.",
            snippet: Some("ENV NODE_EXTRA_CA_CERTS=/usr/local/share/ca-certificates/company-ca.crt"),
            remove: None,
        }),
        "PYTHONHTTPSVERIFY" if off(value) => Some(Insecure {
            title: "Python skips certificate checks",
            detail: "PYTHONHTTPSVERIFY=0 turns off certificate checks for Python's standard HTTPS requests, in the build and in containers made from the image.",
            fix: "Remove it, and add your certificate authority to the image's trust store instead.",
            snippet: Some(CA_SNIPPET),
            remove: None,
        }),
        "NPM_CONFIG_STRICT_SSL" if off(value) => Some(Insecure {
            title: "npm's certificate checks are turned off",
            detail: "NPM_CONFIG_STRICT_SSL=false lets npm accept any certificate from the registry, so anyone between the builder and the registry can swap a package.",
            fix: "Remove it. For a registry with its own certificate authority, set NPM_CONFIG_CAFILE instead.",
            snippet: Some("ENV NPM_CONFIG_CAFILE=/usr/local/share/ca-certificates/company-ca.crt"),
            remove: None,
        }),
        "GIT_SSL_NO_VERIFY" if on(value) => Some(Insecure {
            title: "git's certificate checks are turned off",
            detail: "GIT_SSL_NO_VERIFY lets git accept any server certificate, so anyone between the builder and the server can send different code.",
            fix: "Remove it. For a server with its own certificate authority, set GIT_SSL_CAINFO instead.",
            snippet: Some("ENV GIT_SSL_CAINFO=/usr/local/share/ca-certificates/company-ca.crt"),
            remove: None,
        }),
        _ => None,
    }
}

fn insecure_downloads(o: &mut Out<'_>) {
    let p = o.p;
    for ins in &p.instructions {
        let found = match ins.keyword.as_str() {
            "RUN" => insecure_run(ins),
            "ENV" if INSECURE_VARIABLES.iter().any(|name| ins.args.contains(name)) => env_decls(&ins.args).iter().find_map(|(k, v)| insecure_env(k, v)),
            _ => None,
        };
        let Some(f) = found else { continue };
        let edits = f.remove.map(|flag| replace_once(p, ins, &format!("{flag} "), " ")).unwrap_or_default();
        o.at(&INSECURE_DOWNLOAD, ins, text(f.title, f.detail, f.fix, f.snippet.map(str::to_string)), edits);
    }
}

fn insecure_builds(o: &mut Out<'_>) {
    let p = o.p;
    for ins in p.instructions.iter().filter(|i| i.keyword == "RUN") {
        if ins.flag_value("security").is_some_and(|v| v.eq_ignore_ascii_case("insecure")) {
            o.at(
                &INSECURE_BUILD,
                ins,
                text(
                    "This RUN runs with every privilege",
                    "--security=insecure gives the step every Linux capability and the builder's devices, as a privileged container has. A package or script it runs can take over the builder, and the build only works with --allow security.insecure on a builder that permits it.",
                    "Remove --security=insecure. If a step really needs it, build that part on its own, on a builder you keep for it.",
                    None,
                ),
                Vec::new(),
            );
        } else if ins.flag_value("network").is_some_and(|v| v.eq_ignore_ascii_case("host")) {
            o.at_as(
                &INSECURE_BUILD,
                Note,
                ins,
                text(
                    "This RUN uses the host's network",
                    "--network=host lets the step reach whatever the builder's host can, services on its localhost included, so what it downloads or sends depends on the machine that builds it. Builds need --allow network.host for it.",
                    "Use the default network unless the step needs something only the host can reach.",
                    None,
                ),
                Vec::new(),
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Key {
    Ssh,
    SshFolder,
    PrivateFile,
    Npmrc,
    Pypirc,
    Env,
}

/// Names a certificate or a public key goes by, which are safe to ship.
fn public_name(stem: &str) -> bool {
    stem.split(['-', '_', '.']).any(|w| {
        matches!(
            w,
            "ca" | "cert"
                | "certs"
                | "certificate"
                | "chain"
                | "fullchain"
                | "bundle"
                | "root"
                | "intermediate"
                | "trust"
                | "crt"
                | "pub"
                | "public"
                | "gpg"
                | "pgp"
                | "apt"
                | "repo"
                | "keyring"
                | "archive"
                | "signing"
                | "release"
        )
    })
}

/// What a COPY or ADD source is, when it's a key or credentials file.
fn key_kind(source: &str) -> Option<Key> {
    let path = source.trim_matches('"').trim_end_matches('/').to_ascii_lowercase();
    let base = path.rsplit('/').next().unwrap_or(&path);
    if matches!(base, "id_rsa" | "id_dsa" | "id_ecdsa" | "id_ed25519") {
        return Some(Key::Ssh);
    }
    if base == ".ssh" || path.contains("/.ssh/") || path.starts_with(".ssh/") {
        return Some(Key::SshFolder);
    }
    match base {
        ".npmrc" => return Some(Key::Npmrc),
        ".pypirc" => return Some(Key::Pypirc),
        ".env" => return Some(Key::Env),
        _ => {}
    }
    if let Some(variant) = base.strip_prefix(".env.") {
        return (!matches!(variant, "example" | "sample" | "template" | "dist" | "defaults")).then_some(Key::Env);
    }
    let stem = base.strip_suffix(".pem").or_else(|| base.strip_suffix(".key"))?;
    (!public_name(stem)).then_some(Key::PrivateFile)
}

fn keys_in_image(o: &mut Out<'_>) {
    let p = o.p;
    let named = |i: &&Instruction| mentions_any(i, &["id_", ".ssh", ".npmrc", ".pypirc", ".env", ".pem", ".key"]);
    for ins in p.instructions.iter().filter(|i| matches!(i.keyword.as_str(), "COPY" | "ADD")).filter(named) {
        let parts: Vec<String> = match &ins.json {
            Some(w) => w.clone(),
            None => ins.args.split_whitespace().filter(|w| !w.starts_with("<<")).map(str::to_string).collect(),
        };
        if parts.len() < 2 {
            continue;
        }
        let Some((source, kind)) = parts[..parts.len() - 1].iter().find_map(|s| key_kind(s).map(|k| (s.trim_matches('"'), k))) else { continue };
        let name = source.rsplit('/').find(|s| !s.is_empty()).unwrap_or(source);
        let (what, reads, fix, snippet) = match kind {
            Key::Ssh => (
                "an SSH private key".to_string(),
                "the key",
                "Don't copy keys into the image. Forward your SSH agent to the step that needs it with RUN --mount=type=ssh.",
                "RUN --mount=type=ssh git clone git@github.com:owner/repo.git\n\n# docker build --ssh default .",
            ),
            Key::SshFolder => (
                "an .ssh folder".to_string(),
                "the keys in it",
                "Don't copy keys into the image. Forward your SSH agent to the step that needs it with RUN --mount=type=ssh.",
                "RUN --mount=type=ssh git clone git@github.com:owner/repo.git\n\n# docker build --ssh default .",
            ),
            Key::PrivateFile => (
                name.to_string(),
                "the key",
                "Mount it only for the step that needs it with RUN --mount=type=secret, or into the container when it runs.",
                "RUN --mount=type=secret,id=tls_key,target=/run/secrets/tls.key <command that needs it>\n\n# docker build --secret id=tls_key,src=tls.key .",
            ),
            Key::Npmrc => (
                ".npmrc".to_string(),
                "the registry tokens in it",
                "Mount it only for the install with RUN --mount=type=secret, and leave it out with .dockerignore.",
                "RUN --mount=type=secret,id=npmrc,target=/root/.npmrc npm ci\n\n# docker build --secret id=npmrc,src=$HOME/.npmrc .",
            ),
            Key::Pypirc => (
                ".pypirc".to_string(),
                "the index passwords in it",
                "Mount it only for the step that needs it with RUN --mount=type=secret, and leave it out with .dockerignore.",
                "RUN --mount=type=secret,id=pypirc,target=/root/.pypirc <command that needs it>\n\n# docker build --secret id=pypirc,src=$HOME/.pypirc .",
            ),
            Key::Env => (
                name.to_string(),
                "the settings in it",
                "Pass settings to the container when it starts instead, and leave the file out with .dockerignore.",
                "# docker run --env-file .env <image>",
            ),
        };
        o.at(
            &KEY_IN_IMAGE,
            ins,
            text(
                format!("{} puts {what} in the image", ins.keyword),
                format!(
                    "Every file {} adds stays in its layer, even when a later step deletes it, so anyone who can pull the image can read {reads}.",
                    ins.keyword
                ),
                fix,
                Some(snippet.to_string()),
            ),
            Vec::new(),
        );
    }
}

// ───────────── End of life ─────────────

fn end_of_life(o: &mut Out<'_>) {
    let p = o.p;
    let today = super::eol::today();
    let source = format!("Dates from endoflife.date, as of {}.", super::eol::day(super::eol::TAKEN));
    for (n, stage) in p.stages.iter().enumerate() {
        let base = &stage.base;
        if base.is_empty() || base == "scratch" || base.contains('$') || is_stage_ref(p, base, n) {
            continue;
        }
        let Some(v) = super::eol::check(base, today) else { continue };
        let from = &p.instructions[stage.instructions[0]];
        let release = &v.release;
        let (severity, title, mut detail) = match (v.stage, v.underneath) {
            (super::eol::Stage::Ended(day), false) => (
                Warning,
                format!("{release} is past its end of life"),
                format!(
                    "{release} reached its end of life on {}, so security problems found since then stay in every image built on it.",
                    super::eol::day(day)
                ),
            ),
            (super::eol::Stage::Ended(day), true) => (
                Warning,
                format!("{base} is built on {release}, past its end of life"),
                format!("{release} reached its end of life on {}, so the system packages in {base} get no more security fixes.", super::eol::day(day)),
            ),
            (super::eol::Stage::LongTerm { regular, until }, underneath) => (
                Note,
                if underneath { format!("{base} is built on {release}, in long-term support only") } else { format!("{release} is in long-term support only") },
                format!(
                    "Regular security support for {release} ended on {}. Debian LTS keeps fixing it until {}.{}",
                    super::eol::day(regular),
                    super::eol::day(until),
                    v.newest.as_deref().map(|n| format!(" {n} is the current release.")).unwrap_or_default()
                ),
            ),
        };
        if let Some((also, day)) = &v.also {
            detail.push_str(&format!(" The {also} under it reached its end of life on {} too.", super::eol::day(*day)));
        }
        detail.push(' ');
        detail.push_str(&source);
        let pinned = if base.contains('@') { " Then pin its digest again." } else { "" };
        let fix = match (&v.replacement, &v.newest, v.underneath) {
            (Some(r), _, true) => format!("Use {r}, which is built on a supported release.{pinned}"),
            (Some(r), Some(newest), false) => format!("Move to {r}: {newest}, with the same variant.{pinned}"),
            (Some(r), None, false) => format!("Move to {r}.{pinned}"),
            (None, Some(newest), _) => format!("Move to {newest}."),
            (None, None, _) => "Move to a release that's still supported.".to_string(),
        };
        let edits = v.replacement.as_deref().map(|r| replace_in(p, from, base, r)).unwrap_or_default();
        let snippet = v.replacement.as_deref().map(|r| p.lines[from.line - 1].trim().replacen(base.as_str(), r, 1));
        o.at_as(&BASE_EOL, severity, from, text(title, detail, fix, snippet), edits);
    }
}

/// Runs every check on a parsed Dockerfile and its context.
pub fn check(p: &Parsed, ctx: &ContextFacts) -> Vec<Finding> {
    let mut o = Out { p, skipped: p.skipped_checks(), findings: Vec::new() };
    for e in &p.errors {
        let ins = p.instructions.iter().find(|i| i.line == e.line);
        o.push(
            &PARSE_ERROR,
            ins,
            (e.line, ins.map_or(e.line, |i| i.end_line)),
            text(e.message.clone(), "Docker stops the build here.", "Fix this line.", None),
            Vec::new(),
        );
    }
    exec_forms(&mut o);
    entrypoint_and_cmd(&mut o);
    repeated(&mut o);
    workdirs(&mut o);
    scopes(&mut o);
    stages(&mut o);
    casing(&mut o);
    exposes(&mut o);
    legacy(&mut o);
    root(&mut o);
    secrets(&mut o);
    runs_checks(&mut o);
    layer_order(&mut o);
    dockerignore(&mut o, ctx);
    sdk_in_final(&mut o);
    bases(&mut o);
    secrets_in_source(&mut o);
    insecure_downloads(&mut o);
    insecure_builds(&mut o);
    keys_in_image(&mut o);
    end_of_life(&mut o);
    let mut findings = o.findings;
    let rank = |s: Severity| match s {
        Problem => 0,
        Warning => 1,
        Note => 2,
    };
    findings.sort_by(|a, b| rank(a.severity).cmp(&rank(b.severity)).then(a.line.cmp(&b.line)).then(a.rule.cmp(b.rule)));
    findings
}

#[cfg(test)]
mod tests {
    use super::super::dockerfile::parse;
    use super::*;

    fn rules_for(text: &str) -> Vec<&'static str> {
        check(&parse(text), &ContextFacts::default()).into_iter().map(|f| f.rule).collect()
    }

    fn fires(rule: &str, text: &str) {
        assert!(rules_for(text).contains(&rule), "{rule} should fire on:\n{text}\ngot {:?}", rules_for(text));
    }

    fn quiet(rule: &str, text: &str) {
        assert!(!rules_for(text).contains(&rule), "{rule} shouldn't fire on:\n{text}");
    }

    #[test]
    fn every_rule_is_on_the_docs_page() {
        let docs = include_str!("../../../website/content/docs/builds.md");
        for id in ALL {
            assert!(docs.contains(&format!("| `{id}` |")), "{id} is missing from the rules table in website/content/docs/builds.md");
        }
    }

    #[test]
    fn every_rule_is_listed_once() {
        let mut ids = ALL.to_vec();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ALL.len());
    }

    #[test]
    fn shell_form_and_its_fix() {
        let p = parse("FROM node:22\nUSER node\nCMD node server.js\n");
        let f = check(&p, &ContextFacts::default()).into_iter().find(|f| f.rule == "shell-form-cmd").unwrap();
        assert_eq!(f.edits[0].text, vec!["CMD [\"node\",\"server.js\"]"]);
        fires("shell-form-entrypoint", "FROM node:22\nUSER node\nENTRYPOINT node app.js\n");
        let piped = check(&parse("FROM node:22\nUSER node\nCMD node a.js | tee log\n"), &ContextFacts::default())
            .into_iter()
            .find(|f| f.rule == "shell-form-cmd")
            .unwrap();
        assert!(!piped.fixable, "a command with shell features can't be rewritten mechanically");
        quiet("shell-form-cmd", "FROM node:22\nUSER node\nCMD [\"node\", \"app.js\"]\n");
    }

    #[test]
    fn entrypoint_with_a_shell_form_cmd() {
        fires("cmd-wrapped-by-entrypoint", "FROM alpine:3.20\nUSER app\nENTRYPOINT [\"/app\"]\nCMD --port 80\n");
        quiet("cmd-wrapped-by-entrypoint", "FROM alpine:3.20\nUSER app\nENTRYPOINT [\"/app\"]\nCMD [\"--port\", \"80\"]\n");
    }

    #[test]
    fn repeated_cmd_keeps_only_the_last() {
        let f = check(&parse("FROM alpine:3.20\nCMD [\"a\"]\nCMD [\"b\"]\n"), &ContextFacts::default())
            .into_iter()
            .find(|f| f.rule == "repeated-instruction")
            .unwrap();
        assert_eq!(f.line, 2);
        quiet("repeated-instruction", "FROM alpine:3.20 AS a\nCMD [\"a\"]\nFROM alpine:3.20\nCMD [\"b\"]\n");
    }

    #[test]
    fn workdir_and_cd() {
        fires("relative-workdir", "FROM alpine:3.20\nWORKDIR app\n");
        quiet("relative-workdir", "FROM alpine:3.20\nWORKDIR /app\nWORKDIR sub\n");
        fires("cd-in-run", "FROM alpine:3.20\nRUN cd /src && make\n");
    }

    #[test]
    fn variables_out_of_scope() {
        let text = "ARG VERSION=1\nFROM alpine:${VERSION}\nLABEL version=$VERSION\n";
        let f = check(&parse(text), &ContextFacts::default()).into_iter().find(|f| f.rule == "arg-not-in-scope").unwrap();
        assert_eq!(f.edits[0].start, 3, "the ARG goes right after the stage's FROM");
        quiet("arg-not-in-scope", "ARG VERSION=1\nFROM alpine:${VERSION}\nARG VERSION\nLABEL version=$VERSION\n");
        fires("undefined-variable", "FROM alpine:3.20\nCOPY $SRC /app\n");
        quiet("undefined-variable", "FROM alpine:3.20\nENV PATH=/app/bin:$PATH\nCOPY --from=x --platform=$TARGETPLATFORM a /b\n");
    }

    #[test]
    fn stage_references() {
        fires("copy-from-unknown-stage", "FROM alpine:3.20\nCOPY --from=build /out /app\nFROM alpine:3.20 AS build\n");
        quiet(
            "copy-from-unknown-stage",
            "FROM alpine:3.20 AS build\nFROM alpine:3.20\nCOPY --from=build /out /app\nCOPY --from=0 /a /b\nCOPY --from=nginx:1 /etc/nginx /etc/nginx\n",
        );
        fires("duplicate-stage-name", "FROM alpine:3.20 AS a\nFROM alpine:3.20 AS a\n");
        fires("stage-name-casing", "FROM alpine:3.20 AS Build\n");
        fires("from-as-casing", "FROM alpine:3.20 as build\n");
    }

    #[test]
    fn casing_expose_maintainer_and_copy_destinations() {
        fires("instruction-casing", "FROM alpine:3.20\nrun echo hi\n");
        quiet("instruction-casing", "from alpine:3.20\nrun echo hi\n");
        fires("expose-invalid", "FROM alpine:3.20\nEXPOSE 8080:80\n");
        quiet("expose-invalid", "FROM alpine:3.20\nEXPOSE 80 443/tcp 5000-5010/udp $PORT\n");
        fires("expose-ssh", "FROM alpine:3.20\nEXPOSE 22\n");
        let m = check(&parse("FROM alpine:3.20\nMAINTAINER Ana <ana@example.com>\n"), &ContextFacts::default())
            .into_iter()
            .find(|f| f.rule == "maintainer-deprecated")
            .unwrap();
        assert_eq!(m.edits[0].text, vec!["LABEL org.opencontainers.image.authors=\"Ana <ana@example.com>\""]);
        fires("copy-destination-not-folder", "FROM alpine:3.20\nCOPY a b /app\n");
        quiet("copy-destination-not-folder", "FROM alpine:3.20\nCOPY a b /app/\nCOPY a /app\n");
        fires("legacy-key-value", "FROM alpine:3.20\nENV MODE production\n");
    }

    #[test]
    fn root_users() {
        let f = check(&parse("FROM node:22\nCOPY . .\nCMD [\"node\", \"app.js\"]\n"), &ContextFacts::default())
            .into_iter()
            .find(|f| f.rule == "runs-as-root")
            .unwrap();
        assert_eq!(f.edits[0].text, vec!["USER node"]);
        assert_eq!(f.edits[0].start, 3);
        fires("runs-as-root", "FROM python:3.12-slim\nUSER root\n");
        quiet("runs-as-root", "FROM python:3.12-slim\nRUN useradd app\nUSER app\n");
        quiet("runs-as-root", "FROM gcr.io/distroless/static-debian12:nonroot\n");
        quiet("runs-as-root", "FROM alpine:3.20 AS build\nFROM alpine:3.20\nUSER 1000\n");
    }

    #[test]
    fn secrets_in_args_and_env() {
        fires("secret-in-arg-or-env", "FROM alpine:3.20\nARG NPM_TOKEN\n");
        fires("secret-in-arg-or-env", "FROM alpine:3.20\nENV DB_PASSWORD=hunter2\n");
        quiet("secret-in-arg-or-env", "FROM alpine:3.20\nENV GPG_KEY=ABCD PUBLIC_KEY=x TOKEN_FILE=/run/secrets/t\n");
        let skipped = "# check=skip=SecretsUsedInArgOrEnv\nFROM alpine:3.20\nARG NPM_TOKEN\n";
        quiet("secret-in-arg-or-env", skipped);
        quiet("secret-in-arg-or-env", "FROM alpine:3.20\n# quayside ignore=secret-in-arg-or-env\nARG NPM_TOKEN\n");
    }

    #[test]
    fn risky_runs() {
        fires("pipe-to-shell", "FROM alpine:3.20\nRUN curl -fsSL https://get.example.com | sh\n");
        fires("sudo-in-run", "FROM ubuntu:24.04\nRUN sudo apt-get update\n");
        fires("chmod-777", "FROM alpine:3.20\nRUN chmod -R 777 /app\n");
        fires("apt-upgrade", "FROM ubuntu:24.04\nRUN apt-get update && apt-get upgrade -y\n");
    }

    #[test]
    fn apt_installs_and_their_fixes() {
        let text = "FROM debian:12\nRUN apt-get update && \\\n    apt-get install curl\n";
        let found = check(&parse(text), &ContextFacts::default());
        let rules: Vec<&str> = found.iter().map(|f| f.rule).collect();
        for r in ["apt-install-without-yes", "apt-install-recommends", "apt-lists-left"] {
            assert!(rules.contains(&r), "{r}: {rules:?}");
        }
        let lists = found.iter().find(|f| f.rule == "apt-lists-left").unwrap();
        assert_eq!(lists.edits[0].text, vec!["    apt-get install curl \\", "    && rm -rf /var/lib/apt/lists/*"]);
        fires("apt-update-alone", "FROM debian:12\nRUN apt-get update\nRUN apt-get install -y curl\n");
        quiet("apt-lists-left", "FROM debian:12\nRUN apt-get update && apt-get install -y --no-install-recommends curl && rm -rf /var/lib/apt/lists/*\n");
        quiet("apt-lists-left", "FROM debian:12\nRUN --mount=type=cache,target=/var/lib/apt apt-get update && apt-get install -y curl\n");
    }

    #[test]
    fn other_package_managers() {
        fires("apk-cache-left", "FROM alpine:3.20\nRUN apk add curl\n");
        quiet("apk-cache-left", "FROM alpine:3.20\nRUN apk add --no-cache curl\n");
        fires("pip-cache-left", "FROM python:3.12\nRUN pip install -r requirements.txt\n");
        quiet("pip-cache-left", "FROM python:3.12\nENV PIP_NO_CACHE_DIR=1\nRUN pip install -r requirements.txt\n");
        fires("yum-cache-left", "FROM fedora:40\nRUN dnf install -y git\n");
        fires("cache-mount", "FROM node:22\nRUN npm ci\n");
        quiet("cache-mount", "FROM node:22\nRUN --mount=type=cache,target=/root/.npm npm ci\n");
    }

    #[test]
    fn layer_order_and_the_build_context() {
        fires("copy-before-install", "FROM node:22\nWORKDIR /app\nCOPY . .\nRUN npm ci\n");
        quiet("copy-before-install", "FROM node:22\nWORKDIR /app\nCOPY package*.json ./\nRUN npm ci\nCOPY . .\n");
        let ctx = ContextFacts {
            folder: Some("/x".into()),
            found: vec![super::super::context::Found { path: "node_modules".into(), name: "node_modules", why: "", ignored: false }],
            ..ContextFacts::default()
        };
        let f = check(&parse("FROM node:22\nCOPY . .\n"), &ctx).into_iter().find(|f| f.rule == "no-dockerignore").unwrap();
        assert_eq!(f.edits[0].target, Target::Ignore);
        assert!(f.edits[0].text.contains(&"node_modules".to_string()));
        let with_ignore = ContextFacts { ignore: Some(super::super::context::Ignore::parse(".git\n")), ..ctx };
        let gaps = check(&parse("FROM node:22\nCOPY . .\n"), &with_ignore).into_iter().find(|f| f.rule == "dockerignore-gaps").unwrap();
        assert_eq!(gaps.edits[0].text, vec!["node_modules"]);
    }

    #[test]
    fn size_rules() {
        fires("build-tools-in-final-image", "FROM golang:1.23\nRUN go build -o /app .\n");
        quiet(
            "build-tools-in-final-image",
            "FROM golang:1.23 AS build\nRUN go build -o /app .\nFROM gcr.io/distroless/static-debian12\nCOPY --from=build /app /app\n",
        );
        fires("build-tools-in-final-image", "FROM debian:12\nRUN apt-get install -y build-essential\n");
        fires("add-instead-of-copy", "FROM alpine:3.20\nADD app.py /app/\n");
        quiet("add-instead-of-copy", "FROM alpine:3.20\nADD rootfs.tar.gz /\n");
        fires("add-url-without-checksum", "FROM alpine:3.20\nADD https://example.com/tool /usr/bin/tool\n");
        quiet("add-url-without-checksum", "FROM alpine:3.20\nADD --checksum=sha256:abc https://example.com/tool /usr/bin/tool\n");
        fires("dev-dependencies-in-final-image", "FROM node:22\nCOPY . .\nRUN npm ci\n");
        quiet("dev-dependencies-in-final-image", "FROM node:22\nCOPY . .\nRUN npm ci --omit=dev\n");
        fires("consecutive-runs", "FROM alpine:3.20\nRUN a\nRUN b\nRUN c\nRUN d\n");
    }

    #[test]
    fn base_image_tags() {
        fires("base-latest-tag", "FROM ubuntu\n");
        fires("base-latest-tag", "FROM ubuntu:latest\n");
        fires("base-not-pinned", "FROM ubuntu:24.04\n");
        quiet("base-not-pinned", "FROM ubuntu:24.04@sha256:abc\n");
        quiet("base-latest-tag", "FROM ubuntu:24.04 AS base\nFROM base\nFROM scratch\nFROM $IMAGE\nFROM localhost:5000/app:1\n");
    }

    #[test]
    fn parse_errors_are_findings() {
        fires("parse-error", "FROM alpine:3.20\nRUNN echo\n");
    }

    fn finding(rule: &str, text: &str) -> Finding {
        check(&parse(text), &ContextFacts::default()).into_iter().find(|f| f.rule == rule).unwrap_or_else(|| panic!("{rule} should fire on:\n{text}"))
    }

    #[test]
    fn credentials_written_into_the_file() {
        let github = format!("ghp_{}", "a1".repeat(18));
        let f = finding("secret-in-source", &format!("FROM alpine:3.25\nENV REPO_TOKEN={github}\n"));
        assert!(f.detail.contains("ghp_****") && !f.detail.contains(&github), "the value is masked: {}", f.detail);
        assert_eq!((f.line, f.severity), (2, Problem));
        let aws = format!("AKIA{}", "Q7".repeat(8));
        let c = finding("secret-in-source", &format!("FROM alpine:3.25\n# deploy with {aws}\n"));
        assert!(c.detail.contains("comment") && c.detail.contains("AKIA****"), "{}", c.detail);
        for value in [
            format!("glpat-{}", "y".repeat(20)),
            format!("xoxb-{}", "1".repeat(12)),
            format!("npm_{}", "Z".repeat(36)),
            format!("github_pat_{}", "b".repeat(30)),
        ] {
            fires("secret-in-source", &format!("FROM alpine:3.25\nRUN echo {value} > /tmp/t\n"));
        }
        let key = format!(
            "FROM alpine:3.25\nCOPY <<EOF /root/.ssh/id\n{}\nabc\n-----END OPENSSH PRIVATE KEY-----\nEOF\n",
            concat!("-----BEGIN ", "OPENSSH PRIVATE KEY-----")
        );
        let k = finding("secret-in-source", &key);
        assert_eq!((k.line, k.end_line), (3, 5), "the whole key block");
        let url = finding("secret-in-source", "FROM alpine:3.25\nRUN git clone https://ana:s3cr3t-pa55@git.example.com/acme/app.git\n");
        assert!(url.detail.contains("ana:****@") && !url.detail.contains("s3cr3t"), "{}", url.detail);
        let login = finding("secret-in-source", "FROM docker:27-cli\nRUN docker login -u ana -p hunter2 registry.example.com\n");
        assert!(login.title.contains("login") && !login.detail.contains("hunter2"), "{}", login.detail);
        quiet("secret-in-source", "FROM alpine:3.25\nRUN git clone https://ana:${GIT_TOKEN}@git.example.com/acme/app.git\n");
        quiet("secret-in-source", "FROM alpine:3.25\nRUN curl -u ana:<password> https://user:<password>@example.com\n");
        quiet("secret-in-source", "FROM docker:27-cli\nRUN docker login -u ana --password-stdin registry.example.com < /run/secrets/pw\n");
        quiet("secret-in-source", "FROM docker:27-cli\nRUN docker login -u ana -p $REGISTRY_PASSWORD registry.example.com\n");
        quiet("secret-in-source", "FROM alpine:3.25\nENV AWS_REGION=eu-west-1\nRUN echo $AWS_ACCESS_KEY_ID\n");
        quiet("secret-in-source", &format!("FROM alpine:3.25\n# quayside ignore=secret-in-source\nENV REPO_TOKEN={github}\n"));
    }

    #[test]
    fn downloads_that_skip_their_checks() {
        let f = finding("insecure-download", "FROM alpine:3.25\nRUN curl -k -o /tmp/tool https://example.com/tool && chmod +x /tmp/tool\n");
        assert_eq!(f.edits[0].text, vec!["RUN curl -o /tmp/tool https://example.com/tool && chmod +x /tmp/tool"]);
        assert!(
            !finding("insecure-download", "FROM alpine:3.25\nRUN curl -fsSLk https://example.com/a.tgz -o /tmp/a.tgz\n").fixable,
            "a flag in a cluster is left to you"
        );
        assert!(
            !finding("insecure-download", "FROM alpine:3.25\nRUN curl -k https://example.com/list -o /tmp/l && sort -k 2 /tmp/l\n").fixable,
            "sort's -k stays"
        );
        for text in [
            "FROM alpine:3.25\nRUN curl --insecure -o /tmp/a https://example.com/a\n",
            "FROM alpine:3.25\nRUN wget --no-check-certificate https://example.com/a.tgz\n",
            "FROM python:3.13-slim\nRUN pip install --trusted-host pypi.org -r requirements.txt\n",
            "FROM node:24-slim\nRUN npm config set strict-ssl false && npm ci\n",
            "FROM alpine:3.25\nRUN git -c http.sslVerify=false clone https://git.example.com/app.git\n",
            "FROM node:24-slim\nENV NODE_TLS_REJECT_UNAUTHORIZED=0\n",
            "FROM alpine:3.25\nENV GIT_SSL_NO_VERIFY=true\n",
            "FROM alpine:3.25\nRUN curl -fsSL http://get.example.com/install.sh | sh\n",
            "FROM debian:13\nRUN wget http://downloads.example.com/tool.deb && dpkg -i tool.deb\n",
        ] {
            fires("insecure-download", text);
        }
        quiet("insecure-download", "FROM alpine:3.25\nRUN curl -fsSL https://example.com/install.sh -o /tmp/install.sh\n");
        quiet("insecure-download", "FROM alpine:3.25\nRUN curl -o /tmp/data.json http://example.com/data.json\n");
        quiet("insecure-download", "FROM alpine:3.25\nRUN curl -fsS http://localhost:8080/ready | sh\n");
        quiet("insecure-download", "FROM alpine:3.25\nHEALTHCHECK CMD curl -f http://localhost:8080/health || exit 1\n");
        quiet("insecure-download", "FROM node:24-slim\nENV NODE_TLS_REJECT_UNAUTHORIZED=1\n");
        quiet("insecure-download", "FROM alpine:3.25\nRUN sort -k 2 /etc/list\n");
    }

    #[test]
    fn privileged_and_host_network_steps() {
        let f = finding("insecure-build", "FROM alpine:3.25\nRUN --security=insecure ./setup.sh\n");
        assert_eq!(f.severity, Warning);
        let n = finding("insecure-build", "FROM alpine:3.25\nRUN --network=host apk add --no-cache curl\n");
        assert_eq!(n.severity, Note, "the host's network is a note");
        quiet("insecure-build", "FROM alpine:3.25\nRUN --network=none make test\nRUN --security=sandbox make\n");
    }

    #[test]
    fn keys_and_credential_files_copied_in() {
        for text in [
            "FROM alpine:3.25\nCOPY id_rsa /root/.ssh/id_rsa\n",
            "FROM alpine:3.25\nCOPY .ssh /root/.ssh\n",
            "FROM nginx:1.29\nADD certs/server.key /etc/nginx/\n",
            "FROM alpine:3.25\nCOPY *.pem /certs/\n",
            "FROM node:24-slim\nCOPY .npmrc package.json ./\n",
            "FROM python:3.13-slim\nCOPY [\".pypirc\", \"/root/\"]\n",
            "FROM node:24-slim\nCOPY .env.production ./\n",
            "FROM alpine:3.25 AS build\nFROM alpine:3.25\nCOPY --from=build /root/.ssh/id_ed25519 /tmp/\n",
        ] {
            fires("key-in-image", text);
        }
        let f = finding("key-in-image", "FROM nginx:1.29\nADD certs/server.key /etc/nginx/\n");
        assert_eq!((f.title.as_str(), f.severity), ("ADD puts server.key in the image", Problem));
        for text in [
            "FROM alpine:3.25\nCOPY company-ca.pem /usr/local/share/ca-certificates/\n",
            "FROM alpine:3.25\nCOPY id_rsa.pub /root/.ssh/authorized_keys\n",
            "FROM node:24-slim\nCOPY .env.example ./\n",
            "FROM debian:13\nCOPY nodesource-repo.gpg.key /etc/apt/keyrings/\n",
            "FROM node:24-slim\nCOPY . .\n",
        ] {
            quiet("key-in-image", text);
        }
    }

    #[test]
    fn base_images_past_their_end_of_life() {
        let f = finding("base-end-of-life", "FROM --platform=$BUILDPLATFORM node:16-alpine AS build\nRUN npm ci\n");
        assert_eq!((f.title.as_str(), f.severity, f.category), ("Node.js 16 is past its end of life", Warning, Security));
        assert!(f.detail.contains("2023-09-11") && f.detail.contains("endoflife.date, as of 2026-12-31"), "{}", f.detail);
        assert_eq!(f.edits[0].text, vec!["FROM --platform=$BUILDPLATFORM node:26-alpine AS build"], "the newest LTS release, same variant");
        assert_eq!(f.snippet.as_deref(), Some("FROM --platform=$BUILDPLATFORM node:26-alpine AS build"));
        let os = finding("base-end-of-life", "FROM node:22-bullseye\n");
        assert_eq!(os.title, "node:22-bullseye is built on Debian 11 (bullseye), past its end of life");
        assert_eq!(os.edits[0].text, vec!["FROM node:22"]);
        let lts = finding("base-end-of-life", "FROM python:3.13-slim-bookworm\n");
        assert_eq!(lts.severity, Note, "Debian 12 still gets LTS fixes");
        assert!(lts.detail.contains("Debian 13 (trixie) is the current release"), "{}", lts.detail);
        assert!(finding("base-end-of-life", "FROM node:16@sha256:0123\n").fix.ends_with("Then pin its digest again."));
        quiet("base-end-of-life", "FROM node:24-alpine\nFROM debian:trixie-slim\nFROM ubuntu:24.04\nFROM gcr.io/distroless/static-debian13\n");
        quiet("base-end-of-life", "ARG NODE=16\nFROM node:${NODE}\n");
        quiet("base-end-of-life", "FROM node:24 AS base\nFROM base\n");
        quiet("base-end-of-life", "# quayside ignore=base-end-of-life\nFROM node:16\n");
    }

    #[test]
    fn quaysides_own_snippets_pass_the_end_of_life_check() {
        for family in ["golang", "rust", "sdk", "maven", "other"] {
            let snippet = multi_stage_snippet(family);
            let ended: Vec<String> =
                check(&parse(&snippet), &ContextFacts::default()).into_iter().filter(|f| f.rule == "base-end-of-life").map(|f| f.title).collect();
            assert!(ended.is_empty(), "{family}: {ended:?}");
        }
    }
}
