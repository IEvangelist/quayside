//! Image builds: argument building and a parser that turns WSLc, BuildKit (`--progress plain`)
//! and Podman output into the same step-by-step progress.

use serde::{Deserialize, Serialize};

use super::{
    Backend,
    cli::operand,
    error::{EngineError, EngineResult},
    model::EngineKind,
    wsl_path,
};

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildSpec {
    pub context: String,
    pub dockerfile: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub build_args: Vec<super::EnvVar>,
    pub target: Option<String>,
    #[serde(default)]
    pub no_cache: bool,
    #[serde(default)]
    pub pull: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    Running,
    Done,
    Cached,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BuildStep {
    pub index: u32,
    pub total: u32,
    pub instruction: String,
    pub status: StepStatus,
    /// The most recent lines this step printed.
    pub output: Vec<String>,
    /// Wall-clock times (Unix ms) the step started and settled.
    #[serde(default)]
    pub started_ms: Option<u64>,
    #[serde(default)]
    pub finished_ms: Option<u64>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl BuildStep {
    /// Moves a step to its final status, stamping when it got there.
    fn settle(&mut self, status: StepStatus) {
        if self.status == StepStatus::Running && status != StepStatus::Running {
            self.finished_ms = Some(now_ms());
        }
        self.status = status;
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BuildProgress {
    pub steps: Vec<BuildStep>,
    pub exporting: bool,
    pub error: Option<String>,
}

const STEP_OUTPUT_LINES: usize = 6;

/// `process "/bin/sh -c make" did not complete successfully: exit code: 2` → a sentence.
fn plain_failure(message: &str) -> String {
    let message = message.trim_start_matches("failed to solve:").trim();
    if let Some(rest) = message.split("process \"").nth(1) {
        if let Some((command, tail)) = rest.split_once("\" did not complete successfully") {
            let command = command.trim_start_matches("/bin/sh -c ").trim().replace("\\\"", "\"");
            let code = tail.rsplit(':').next().map(str::trim).filter(|c| c.chars().all(|ch| ch.is_ascii_digit()) && !c.is_empty());
            return match code {
                Some(code) => format!("The command \"{command}\" failed with exit code {code}."),
                None => format!("The command \"{command}\" failed."),
            };
        }
    }
    message.to_string()
}

/// `[2/3] RUN echo` or `2/3: RUN echo` → (2, 3, "RUN echo").
fn step_header(s: &str) -> Option<(u32, u32, String)> {
    let s = s.trim_start();
    let (counter, rest) = if let Some(r) = s.strip_prefix('[') { r.split_once(']')? } else { s.split_once(':')? };
    let (i, n) = counter.trim().split_once('/')?;
    Some((i.trim().parse().ok()?, n.trim().parse().ok()?, rest.trim().to_string()))
}

impl BuildProgress {
    fn current(&mut self) -> Option<&mut BuildStep> {
        self.steps.iter_mut().rev().find(|s| s.status == StepStatus::Running)
    }

    fn start(&mut self, index: u32, total: u32, instruction: String) {
        for step in self.steps.iter_mut().filter(|s| s.status == StepStatus::Running && s.index != index) {
            step.settle(StepStatus::Done);
        }
        match self.steps.iter_mut().find(|s| s.index == index) {
            Some(step) => {
                if !instruction.is_empty() && !instruction.eq_ignore_ascii_case("CACHED") {
                    step.instruction = instruction;
                }
            }
            None => self.steps.push(BuildStep {
                index,
                total,
                instruction,
                status: StepStatus::Running,
                output: Vec::new(),
                started_ms: Some(now_ms()),
                finished_ms: None,
            }),
        }
        self.steps.sort_by_key(|s| s.index);
    }

    fn set(&mut self, index: u32, status: StepStatus) {
        if let Some(step) = self.steps.iter_mut().find(|s| s.index == index) {
            step.settle(status);
        }
    }

    fn output(&mut self, text: &str) {
        let text = text.trim_end();
        if text.is_empty() {
            return;
        }
        if let Some(step) = self.current() {
            step.output.push(text.to_string());
            let excess = step.output.len().saturating_sub(STEP_OUTPUT_LINES);
            step.output.drain(..excess);
        }
    }

    fn finish_running(&mut self, status: StepStatus) {
        for step in self.steps.iter_mut().filter(|s| s.status == StepStatus::Running) {
            step.settle(status);
        }
    }

    fn fail(&mut self, message: &str) {
        self.finish_running(StepStatus::Failed);
        if self.error.is_none() {
            self.error = Some(plain_failure(message.trim()));
        }
    }

    /// Applies one line of build output; returns whether the visible progress changed.
    pub fn apply(&mut self, raw: &str) -> bool {
        let line = super::parse::strip_ansi(raw);
        let line = line.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return false;
        }

        // BuildKit plain progress: `#7 [2/3] RUN …`, `#7 0.215 output`, `#7 DONE 1.2s`, `#7 CACHED`.
        if let Some(rest) = trimmed.strip_prefix('#') {
            let (id, body) = rest.split_once(' ').unwrap_or((rest, ""));
            if id.chars().all(|c| c.is_ascii_digit()) {
                let body = body.trim();
                if let Some((i, n, instruction)) = step_header(body).filter(|_| body.starts_with('[')) {
                    self.start(i, n, instruction);
                    return true;
                }
                if body.starts_with("exporting to image") || body.starts_with("naming to") {
                    self.finish_running(StepStatus::Done);
                    self.exporting = true;
                    return true;
                }
                if body == "CACHED" {
                    self.finish_running(StepStatus::Cached);
                    return true;
                }
                if body.starts_with("DONE") {
                    self.finish_running(StepStatus::Done);
                    return true;
                }
                if let Some(err) = body.strip_prefix("ERROR:") {
                    self.fail(err);
                    return true;
                }
                // `#7 0.215 output line`
                let text = body.split_once(' ').filter(|(t, _)| t.parse::<f64>().is_ok()).map(|(_, rest)| rest).unwrap_or(body);
                self.output(text);
                return true;
            }
        }

        // Podman: `STEP 2/3: RUN …`, `--> Using cache …`, `--> 1a2b3c`, `COMMIT name`.
        if let Some(rest) = trimmed.strip_prefix("STEP ") {
            if let Some((i, n, instruction)) = step_header(rest) {
                self.start(i, n, instruction);
                return true;
            }
        }
        if let Some(rest) = trimmed.strip_prefix("--> ") {
            self.finish_running(if rest.starts_with("Using cache") { StepStatus::Cached } else { StepStatus::Done });
            return true;
        }
        if trimmed.starts_with("COMMIT") || trimmed.starts_with("exporting to image") {
            self.finish_running(StepStatus::Done);
            self.exporting = true;
            return true;
        }

        // WSL Containers: `[2/3] RUN …`, `[1/3] CACHED`, then indented `  | output`.
        if let Some((i, n, instruction)) = step_header(trimmed).filter(|_| trimmed.starts_with('[')) {
            if instruction.eq_ignore_ascii_case("CACHED") {
                self.set(i, StepStatus::Cached);
            } else {
                self.start(i, n, instruction);
            }
            return true;
        }
        if let Some(text) = trimmed.strip_prefix("| ").or_else(|| (trimmed == "|").then_some("")) {
            if !self.exporting {
                self.output(text);
            }
            return true;
        }

        let lower = trimmed.to_lowercase();
        if let Some(err) = trimmed.strip_prefix("ERROR: ").or_else(|| trimmed.strip_prefix("Error: ")) {
            self.fail(err);
            return true;
        }
        if lower.contains("did not complete successfully") && self.error.is_none() {
            self.fail(trimmed);
            return true;
        }
        self.output(trimmed);
        true
    }

    /// Marks remaining steps done once the engine reports success.
    pub fn complete(&mut self) {
        self.finish_running(StepStatus::Done);
        self.exporting = false;
    }
}

impl Backend {
    fn context_path(&self, path: &str) -> EngineResult<String> {
        let path = operand(path, "folder")?;
        Ok(if self.prefix.is_empty() { path } else { wsl_path(&path) })
    }

    pub fn args_build(&self, spec: &BuildSpec) -> EngineResult<Vec<String>> {
        let mut args: Vec<String> = vec!["build".into()];
        if self.kind != EngineKind::Podman {
            args.extend(["--progress".into(), "plain".into()]);
        }
        if let Some(file) = spec.dockerfile.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            args.extend(["--file".into(), self.context_path(file)?]);
        }
        for tag in &spec.tags {
            let tag = tag.trim();
            if tag.is_empty() {
                continue;
            }
            if tag.chars().any(char::is_whitespace) {
                return Err(EngineError::InvalidInput(format!("“{tag}” isn't a valid image name.")));
            }
            args.extend(["--tag".into(), operand(tag, "image name")?]);
        }
        for arg in &spec.build_args {
            let key = arg.key.trim();
            if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(EngineError::InvalidInput(format!("“{key}” isn't a valid build argument name.")));
            }
            args.extend(["--build-arg".into(), format!("{key}={}", arg.value)]);
        }
        if let Some(target) = spec.target.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            args.extend(["--target".into(), operand(target, "build stage")?]);
        }
        if spec.no_cache {
            args.push("--no-cache".into());
        }
        if spec.pull {
            args.push("--pull".into());
        }
        args.push(self.context_path(&spec.context)?);
        Ok(self.argv(args))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(lines: &str) -> BuildProgress {
        let mut p = BuildProgress::default();
        for l in lines.lines() {
            p.apply(l);
        }
        p
    }

    #[test]
    fn wslc_output() {
        let p = run(
            "[1/3] FROM docker.io/library/alpine:3.20\n[1/3] CACHED\n[2/3] RUN echo first && echo second\n  | first\n  | second\n[3/3] RUN exit 3\nprocess \"/bin/sh -c exit 3\" did not complete successfully: exit code: 3\nERROR: failed to solve: process failed\nError code: E_FAIL",
        );
        assert_eq!(p.steps.len(), 3);
        assert_eq!(p.steps[0].status, StepStatus::Cached);
        assert_eq!(p.steps[1].status, StepStatus::Done);
        assert_eq!(p.steps[1].output, ["first", "second"]);
        assert_eq!(p.steps[2].status, StepStatus::Failed);
        assert_eq!(p.error.as_deref(), Some("The command \"exit 3\" failed with exit code 3."));
        let quoted = run("[1/1] RUN echo \"hi\" && exit 3\nprocess \"/bin/sh -c echo \\\"hi\\\" && exit 3\" did not complete successfully: exit code: 3");
        assert_eq!(quoted.error.as_deref(), Some("The command \"echo \"hi\" && exit 3\" failed with exit code 3."));
    }

    #[test]
    fn buildkit_plain_output() {
        let p = run(
            "#1 [internal] load build definition\n#1 DONE 0.0s\n#5 [1/2] FROM docker.io/library/alpine\n#5 CACHED\n#6 [2/2] RUN apk add curl\n#6 0.512 fetch https://x\n#6 DONE 2.1s\n#7 exporting to image\n#7 DONE 0.1s",
        );
        assert_eq!(p.steps.len(), 2);
        assert_eq!(p.steps[0].status, StepStatus::Cached);
        assert_eq!(p.steps[1].output, ["fetch https://x"]);
        assert_eq!(p.steps[1].status, StepStatus::Done);
        assert!(p.exporting);
    }

    #[test]
    fn podman_output() {
        let p = run("STEP 1/2: FROM alpine\nSTEP 2/2: RUN echo hi\n--> Using cache 1a2b\nCOMMIT app\nSuccessfully tagged localhost/app:latest");
        assert_eq!(p.steps[0].status, StepStatus::Done);
        assert_eq!(p.steps[1].status, StepStatus::Cached);
        let failed = run("STEP 1/1: RUN exit 2\nError: building at STEP \"RUN exit 2\": exit status 2");
        assert_eq!(failed.steps[0].status, StepStatus::Failed);
    }

    #[test]
    fn build_arguments() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let spec = BuildSpec {
            context: r"C:\src\app".into(),
            dockerfile: Some(r"C:\src\app\Dockerfile.dev".into()),
            tags: vec!["app:dev".into()],
            build_args: vec![super::super::EnvVar { key: "MODE".into(), value: "debug".into() }],
            target: Some("runtime".into()),
            no_cache: true,
            pull: false,
        };
        assert_eq!(
            wslc.args_build(&spec).unwrap(),
            [
                "build",
                "--progress",
                "plain",
                "--file",
                r"C:\src\app\Dockerfile.dev",
                "--tag",
                "app:dev",
                "--build-arg",
                "MODE=debug",
                "--target",
                "runtime",
                "--no-cache",
                r"C:\src\app"
            ]
        );
        assert!(wslc.args_build(&BuildSpec { context: "--x".into(), ..Default::default() }).is_err());
        assert!(wslc.args_build(&BuildSpec { context: "c".into(), tags: vec!["bad tag".into()], ..Default::default() }).is_err());
    }
}
