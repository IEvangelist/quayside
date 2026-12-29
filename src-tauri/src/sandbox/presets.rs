//! Agent presets: a sandbox made to run one coding agent. Each names an image that has what the
//! agent needs to install, the hosts it reaches (its model API, its package registry and
//! github.com), the keys it reads from its environment, the command that installs it and the one
//! that runs it. Picking one in New Sandbox fills those in; everything stays editable, and the
//! review shows the result like any other sandbox's.

use serde::Serialize;

use super::Limits;

/// Where a preset's project folder appears, and where its commands start.
pub const WORKSPACE: &str = "/workspace";

const NODE: &str = "docker.io/library/node:22-bookworm";
const PYTHON: &str = "docker.io/library/python:3.12-bookworm";

/// Enough for an agent and the builds it runs, and a ceiling on runaway processes.
const AGENT_LIMITS: Limits = Limits { cpus: None, memory_mb: Some(4096), swap_mb: Some(0), pids: Some(2048) };

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    /// Who makes the agent.
    pub vendor: &'static str,
    pub image: &'static str,
    pub hosts: &'static [&'static str],
    /// Environment variables the agent reads its key from. Quayside passes the ones you've saved.
    pub keys: &'static [&'static str],
    /// Runs once inside the sandbox, the first time it starts.
    pub install: &'static str,
    /// What runs the agent in a terminal.
    pub command: &'static str,
    pub limits: Limits,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "claude-code",
        name: "Claude Code",
        vendor: "Anthropic",
        image: NODE,
        hosts: &["api.anthropic.com", "registry.npmjs.org", "github.com"],
        keys: &["ANTHROPIC_API_KEY"],
        install: "npm install -g @anthropic-ai/claude-code",
        command: "claude",
        limits: AGENT_LIMITS,
    },
    Preset {
        id: "codex",
        name: "Codex CLI",
        vendor: "OpenAI",
        image: NODE,
        hosts: &["api.openai.com", "registry.npmjs.org", "github.com"],
        keys: &["OPENAI_API_KEY"],
        install: "npm install -g @openai/codex",
        command: "codex",
        limits: AGENT_LIMITS,
    },
    Preset {
        id: "copilot",
        name: "GitHub Copilot CLI",
        vendor: "GitHub",
        image: NODE,
        hosts: &["*.githubcopilot.com", "api.github.com", "github.com", "registry.npmjs.org"],
        keys: &["GH_TOKEN"],
        install: "npm install -g @github/copilot",
        command: "copilot",
        limits: AGENT_LIMITS,
    },
    Preset {
        id: "opencode",
        name: "OpenCode",
        vendor: "SST",
        image: NODE,
        hosts: &["api.anthropic.com", "api.openai.com", "models.dev", "registry.npmjs.org", "github.com"],
        keys: &["ANTHROPIC_API_KEY", "OPENAI_API_KEY"],
        install: "npm install -g opencode-ai",
        command: "opencode",
        limits: AGENT_LIMITS,
    },
    Preset {
        id: "gemini",
        name: "Gemini CLI",
        vendor: "Google",
        image: NODE,
        hosts: &["generativelanguage.googleapis.com", "registry.npmjs.org", "github.com"],
        keys: &["GEMINI_API_KEY"],
        install: "npm install -g @google/gemini-cli",
        command: "gemini",
        limits: AGENT_LIMITS,
    },
    Preset {
        id: "aider",
        name: "Aider",
        vendor: "Aider",
        image: PYTHON,
        hosts: &["api.openai.com", "api.anthropic.com", "pypi.org", "files.pythonhosted.org", "github.com"],
        keys: &["OPENAI_API_KEY", "ANTHROPIC_API_KEY"],
        install: "pip install --no-cache-dir aider-chat",
        command: "aider",
        limits: AGENT_LIMITS,
    },
];

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// The Node.js a microVM sandbox's preset installs, as NVX's Ubuntu userland has none and its
/// commands can't use a package manager: the official build, pinned by its SHA-256.
pub const MICROVM_NODE: (&str, &str) = ("22.24.0", "d97f6cf3dcda8aac8401ffc168b0e6b6debb387a10816752e40e4bc88de33fa2");
/// The host a microVM sandbox's preset downloads Node.js from, besides the preset's own hosts.
pub const MICROVM_HOSTS: &[&str] = &["nodejs.org"];

/// How a preset installs in a microVM sandbox: Node.js into the home folder, checked against its
/// SHA-256, then the preset's own command. None for a preset that needs what the userland lacks
/// (Aider needs Python).
pub fn microvm_install(p: &Preset) -> Option<String> {
    if p.image != NODE {
        return None;
    }
    let (version, sha256) = MICROVM_NODE;
    let file = format!("node-v{version}-linux-x64.tar.xz");
    Some(format!(
        "set -e; mkdir -p \"$HOME/.local\"; cd \"$HOME\"; busybox wget -q -O {file} https://nodejs.org/dist/v{version}/{file}; echo '{sha256}  {file}' | sha256sum -c -; busybox xz -dc {file} | tar -x -C \"$HOME/.local\" --strip-components=1; rm {file}; {}",
        p.install
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::egress;

    #[test]
    fn a_microvm_installs_node_checked_against_its_pin_then_the_agent() {
        let claude = preset("claude-code").unwrap();
        let install = microvm_install(claude).unwrap();
        assert!(install.starts_with("set -e;"), "a step that fails stops the install");
        assert!(install.contains(&format!("https://nodejs.org/dist/v{}/node-v{}-linux-x64.tar.xz", MICROVM_NODE.0, MICROVM_NODE.0)));
        assert!(install.contains(&format!("echo '{}  node-v", MICROVM_NODE.1)) && install.contains("sha256sum -c -"), "{install}");
        assert!(install.ends_with(claude.install), "{install}");
        assert!(install.len() < 2_000, "within an install command's limit");
        assert_eq!(microvm_install(preset("aider").unwrap()), None, "no Python in the userland");
        assert!(MICROVM_HOSTS.iter().all(|h| egress::parse_host(h).is_ok()));
    }

    #[test]
    fn every_preset_is_a_sandbox_quayside_would_accept() {
        let mut ids: Vec<&str> = PRESETS.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), PRESETS.len(), "ids are unique");
        for p in PRESETS {
            assert!(crate::mcp::tools::image_reference(p.image).is_ok(), "{}", p.id);
            let network = egress::Network::Allow { hosts: p.hosts.iter().map(|h| h.to_string()).collect() };
            assert_eq!(egress::normalize(&network).unwrap(), network, "{}: hosts are saved as written", p.id);
            assert!(p.hosts.contains(&"github.com"), "{} reaches github.com", p.id);
            assert!(p.keys.iter().all(|k| crate::sandbox::keys::name_ok(k)), "{}", p.id);
            assert!(!p.install.is_empty() && !p.command.contains(char::is_whitespace), "{}", p.id);
            assert!(p.limits.validate(crate::engine::model::EngineKind::Docker).is_ok(), "{}", p.id);
            let registry = if p.image == PYTHON { "pypi.org" } else { "registry.npmjs.org" };
            assert!(p.hosts.contains(&registry), "{} reaches the registry its install command uses", p.id);
        }
        assert_eq!(preset("claude-code").map(|p| p.command), Some("claude"));
        assert!(preset("cursor").is_none());
    }
}
