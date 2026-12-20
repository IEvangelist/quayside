//! Registry sign-in. Passwords and tokens go to the engine over stdin and are stored by the
//! engine's own credential store; Quayside only remembers which servers you signed in to. For
//! GitHub, Azure, AWS and Google registries, the token can come from the provider's own CLI instead.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

use serde::{Deserialize, Serialize};

use super::{
    ACTION_TIMEOUT, Backend,
    cli::{self, command, command_error, operand},
    error::{EngineError, EngineResult},
    model::EngineKind,
};

pub const DOCKER_HUB: &str = "docker.io";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Registry {
    pub engine: EngineKind,
    pub server: String,
    pub username: String,
    /// Where Quayside learned about the sign-in: `quayside` for a typed token, `docker-config` for
    /// Docker's, or the provider CLI's name (`gh`, `az`, `aws`, `gcloud`) when one supplied the token.
    pub source: String,
}

/// Normalizes what people type (`https://ghcr.io/`, `index.docker.io/v1/`) to a host.
pub fn normalize_server(input: &str) -> EngineResult<String> {
    let s = input.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
    let s = s.split('/').next().unwrap_or_default().to_lowercase();
    let s = match s.as_str() {
        "" | "docker.io" | "index.docker.io" | "registry-1.docker.io" | "registry.hub.docker.com" => DOCKER_HUB.to_string(),
        _ => s,
    };
    if !s.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)) {
        return Err(EngineError::InvalidInput("Enter a registry host, like ghcr.io or myregistry.azurecr.io.".into()));
    }
    operand(&s, "registry")
}

fn store_path(dir: &Path) -> PathBuf {
    dir.join("registries.json")
}

pub fn load(dir: &Path) -> Vec<Registry> {
    crate::persist::load_json(&store_path(dir)).unwrap_or_default()
}

fn save(dir: &Path, list: &[Registry]) -> EngineResult<()> {
    crate::persist::write_json(&store_path(dir), list).map_err(|e| EngineError::Io(format!("Quayside couldn't update its list of registries: {e}")))
}

pub fn remember(dir: &Path, entry: Registry) -> EngineResult<()> {
    let mut list = load(dir);
    list.retain(|r| !(r.engine == entry.engine && r.server == entry.server));
    list.push(entry);
    save(dir, &list)
}

pub fn forget(dir: &Path, engine: EngineKind, server: &str) -> EngineResult<()> {
    let mut list = load(dir);
    list.retain(|r| !(r.engine == engine && r.server == server));
    save(dir, &list)
}

/// Where a registry's API answers: Docker Hub's lives on its own host, and a registry on this
/// computer speaks plain HTTP.
pub fn api_base(server: &str) -> String {
    let host = if server == DOCKER_HUB { "registry-1.docker.io" } else { server };
    let scheme = if super::parse::is_loopback_registry(host) { "http" } else { "https" };
    format!("{scheme}://{host}/v2/")
}

/// Signs in to the registry the way the engines do (`/v2/`, then its token service or basic auth)
/// and reads the HTTP status: `Some(true)` when the registry refused these credentials,
/// `Some(false)` when it took them, `None` when it couldn't be asked.
pub async fn credentials_rejected(server: &str, username: &str, secret: &str) -> Option<bool> {
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).user_agent(concat!("Quayside/", env!("CARGO_PKG_VERSION"))).build().ok()?;
    let base = api_base(server);
    let probe = http.get(&base).send().await.ok()?;
    if probe.status() != reqwest::StatusCode::UNAUTHORIZED {
        return None;
    }
    let challenge = probe.headers().get(reqwest::header::WWW_AUTHENTICATE)?.to_str().ok()?.to_string();
    let reply = if challenge.trim_start().to_ascii_lowercase().starts_with("basic") {
        http.get(&base).basic_auth(username, Some(secret)).send().await.ok()?
    } else {
        http.get(crate::hub::token_url(&challenge)?).basic_auth(username, Some(secret)).send().await.ok()?
    };
    Some(matches!(reply.status(), reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN))
}

/// A provider CLI that can sign in to a registry with the account it's already signed in to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SignInCli {
    GitHub,
    Azure,
    Aws,
    Google,
}

impl SignInCli {
    /// The CLI's command name, also saved as the sign-in's `source`.
    pub fn program(self) -> &'static str {
        match self {
            SignInCli::GitHub => "gh",
            SignInCli::Azure => "az",
            SignInCli::Aws => "aws",
            SignInCli::Google => "gcloud",
        }
    }

    fn display(self) -> &'static str {
        match self {
            SignInCli::GitHub => "GitHub CLI",
            SignInCli::Azure => "Azure CLI",
            SignInCli::Aws => "AWS CLI",
            SignInCli::Google => "Google Cloud CLI",
        }
    }

    fn sign_in_hint(self) -> &'static str {
        match self {
            SignInCli::GitHub => "gh auth login -s write:packages",
            SignInCli::Azure => "az login",
            SignInCli::Aws => "aws configure sso",
            SignInCli::Google => "gcloud auth login",
        }
    }
}

/// Which provider CLI, if any, can sign in to `server` (already normalized).
pub fn sign_in_cli(server: &str) -> Option<SignInCli> {
    let host = server.split(':').next().unwrap_or_default();
    if host == "ghcr.io" {
        Some(SignInCli::GitHub)
    } else if [".azurecr.io", ".azurecr.cn", ".azurecr.us"].iter().any(|s| host.ends_with(s)) {
        Some(SignInCli::Azure)
    } else if host == "public.ecr.aws" || (host.contains(".dkr.ecr.") && (host.ends_with(".amazonaws.com") || host.ends_with(".amazonaws.com.cn"))) {
        Some(SignInCli::Aws)
    } else if host == "gcr.io" || host.ends_with(".gcr.io") || host.ends_with("-docker.pkg.dev") {
        Some(SignInCli::Google)
    } else {
        None
    }
}

/// The region in a private ECR host: `<account>.dkr.ecr.<region>.amazonaws.com`.
fn ecr_region(host: &str) -> Option<&str> {
    host.split(".dkr.ecr.").nth(1)?.split('.').next().filter(|r| !r.is_empty())
}

/// The CLI's arguments for a token, and the username registries expect alongside it.
fn token_command(cli: SignInCli, server: &str) -> Option<(Vec<String>, &'static str)> {
    let host = server.split(':').next().unwrap_or_default();
    let args: Vec<&str> = match cli {
        SignInCli::GitHub => vec!["auth", "token", "--hostname", "github.com"],
        SignInCli::Azure => vec!["acr", "login", "--name", host.split('.').next()?, "--expose-token", "--output", "json", "--only-show-errors"],
        SignInCli::Aws if host == "public.ecr.aws" => vec!["ecr-public", "get-login-password", "--region", "us-east-1"],
        SignInCli::Aws => vec!["ecr", "get-login-password", "--region", ecr_region(host)?],
        SignInCli::Google => vec!["auth", "print-access-token"],
    };
    let username = match cli {
        // GitHub's username is looked up separately; the rest use fixed names.
        SignInCli::GitHub => "",
        SignInCli::Azure => "00000000-0000-0000-0000-000000000000",
        SignInCli::Aws => "AWS",
        SignInCli::Google => "oauth2accesstoken",
    };
    Some((args.into_iter().map(String::from).collect(), username))
}

/// Finds a CLI on PATH. On Windows, `az` and `gcloud` are batch scripts rather than executables.
fn find_cli(name: &str) -> Option<PathBuf> {
    if let Some(exe) = cli::find_executable(name, &[]) {
        return Some(exe);
    }
    if !cfg!(windows) {
        return None;
    }
    let file = format!("{name}.cmd");
    std::env::var_os("PATH").into_iter().flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).map(|dir| dir.join(&file)).find(|p| p.is_file())
}

/// The GitHub account behind `token`, after checking it may use packages. Classic tokens list their
/// scopes; fine-grained ones don't, and the registry has the last word on those.
async fn github_login(token: &str) -> EngineResult<String> {
    let unreachable = |e: &dyn std::fmt::Display| EngineError::Command { message: "Couldn't reach GitHub.".into(), detail: Some(e.to_string()) };
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent(concat!("Quayside/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| unreachable(&e))?;
    let reply = http.get("https://api.github.com/user").bearer_auth(token).header("Accept", "application/vnd.github+json").send().await.map_err(|e| unreachable(&e))?;
    if !reply.status().is_success() {
        return Err(EngineError::InvalidInput(format!(
            "GitHub didn't accept the GitHub CLI's sign-in. Run `{}`, then try again.",
            SignInCli::GitHub.sign_in_hint()
        )));
    }
    let scopes = reply.headers().get("x-oauth-scopes").and_then(|v| v.to_str().ok()).map(String::from);
    if let Some(scopes) = scopes
        && !scopes.split(',').map(str::trim).any(|s| s == "read:packages" || s == "write:packages")
    {
        return Err(EngineError::InvalidInput("Your GitHub CLI sign-in can't use packages yet. Run `gh auth refresh -s write:packages`, then try again.".into()));
    }
    #[derive(Deserialize)]
    struct User {
        login: String,
    }
    reply.json::<User>().await.map(|u| u.login).map_err(|e| unreachable(&e))
}

/// Gets a username and token for `server` from its provider's CLI, which signs in through the
/// provider's own browser flow. The token is handed to the engine and never stored by Quayside.
pub async fn cli_credentials(server: &str) -> EngineResult<(SignInCli, String, String)> {
    let cli = sign_in_cli(server).ok_or_else(|| EngineError::InvalidInput(format!("{server} doesn't have a CLI sign-in. Use a password or access token instead.")))?;
    let (args, username) = token_command(cli, server).ok_or_else(|| EngineError::InvalidInput(format!("Quayside can't tell which {} account {server} belongs to.", cli.display())))?;
    let exe = find_cli(cli.program()).ok_or_else(|| {
        EngineError::InvalidInput(format!("Install the {} to sign in to {server}, or use a password or access token instead.", cli.display()))
    })?;
    let not_signed_in = |e: EngineError| EngineError::Command {
        message: format!("The {} couldn't get a token. Run `{}`, then try again.", cli.display(), cli.sign_in_hint()),
        detail: Some(e.to_string()),
    };
    // `az acr login` can open a browser and wait for you, so it gets longer than a quick lookup.
    let output = cli::run(&exe, &args, std::time::Duration::from_secs(120)).await.map_err(not_signed_in)?;
    let secret = match cli {
        SignInCli::Azure => {
            let value: serde_json::Value = serde_json::from_str(&output).unwrap_or_default();
            value.get("accessToken").and_then(|t| t.as_str()).unwrap_or_default().to_string()
        }
        _ => output.trim().to_string(),
    };
    if secret.is_empty() || secret.contains('\n') {
        return Err(not_signed_in(EngineError::InvalidInput("The CLI didn't print a token.".into())));
    }
    let username = if cli == SignInCli::GitHub { github_login(&secret).await? } else { username.to_string() };
    Ok((cli, username, secret))
}

/// Servers in Docker's own config, so sign-ins made with the `docker` CLI show up too.
pub fn docker_config_servers(config: &str) -> Vec<String> {
    let value: serde_json::Value = serde_json::from_str(config).unwrap_or_default();
    let mut servers: Vec<String> =
        value.get("auths").and_then(|a| a.as_object()).map(|auths| auths.keys().filter_map(|k| normalize_server(k).ok()).collect()).unwrap_or_default();
    servers.sort();
    servers.dedup();
    servers
}

impl Backend {
    fn login_args(&self, server: &str, username: &str) -> Vec<String> {
        let mut args: Vec<String> = if self.kind == EngineKind::Wslc { vec!["registry".into(), "login".into()] } else { vec!["login".into()] };
        args.extend(["--username".into(), username.into(), "--password-stdin".into()]);
        if server != DOCKER_HUB {
            args.push(server.into());
        }
        self.argv(args)
    }

    pub async fn login(&self, server: &str, username: &str, secret: &str) -> EngineResult<String> {
        let server = normalize_server(server)?;
        let username = operand(username, "username")?;
        if secret.is_empty() || secret.contains('\n') {
            return Err(EngineError::InvalidInput("Enter a password or access token.".into()));
        }
        let args = self.login_args(&server, &username);
        let started = crate::telemetry::start();
        let kind = crate::telemetry::CallKind::Command;
        // Writing the secret and waiting for the result share one timeout; a stuck engine is killed.
        let output = match command(&self.exe, &args).stdin(Stdio::piped()).spawn() {
            Ok(child) => cli::finish(child, ACTION_TIMEOUT, Some(secret.as_bytes())).await,
            Err(e) => Err(e.into()),
        };
        let output = match output {
            Ok(output) => output,
            Err(e) => {
                crate::telemetry::process(kind, &self.exe, &args, started, Err(&e));
                return Err(e);
            }
        };
        if output.status.success() {
            crate::telemetry::process(kind, &self.exe, &args, started, Ok(output.status.code()));
            Ok(server)
        } else {
            let err = command_error(&String::from_utf8_lossy(&output.stderr), &String::from_utf8_lossy(&output.stdout));
            crate::telemetry::process(kind, &self.exe, &args, started, Err(&err));
            // The registry, not the engine's wording, says whether the credentials were wrong.
            Err(if credentials_rejected(&server, &username, secret).await == Some(true) {
                EngineError::InvalidInput(format!("{server} didn't accept that username and password or token."))
            } else {
                err
            })
        }
    }

    pub async fn logout(&self, server: &str) -> EngineResult<String> {
        let server = normalize_server(server)?;
        let mut args: Vec<String> = if self.kind == EngineKind::Wslc { vec!["registry".into(), "logout".into()] } else { vec!["logout".into()] };
        if server != DOCKER_HUB {
            args.push(server.clone());
        }
        self.run(args, ACTION_TIMEOUT).await?;
        Ok(server)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_ins_saved_by_0_1_0_still_load() {
        let dir = crate::persist::fixtures::state_dir(&[("v0.1.0/registries.json", "registries.json")]);
        let list = load(&dir);
        crate::persist::fixtures::assert_none_quarantined(&dir);
        assert_eq!(list[0], Registry { engine: EngineKind::Docker, server: "ghcr.io".into(), username: "ana".into(), source: "quayside".into() });
        assert_eq!((list.len(), list[1].engine, list[1].source.as_str()), (2, EngineKind::Wslc, "docker-config"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sign_in_checks_go_to_each_registrys_api() {
        assert_eq!(api_base(DOCKER_HUB), "https://registry-1.docker.io/v2/");
        assert_eq!(api_base("ghcr.io"), "https://ghcr.io/v2/");
        assert_eq!(api_base("localhost:5000"), "http://localhost:5000/v2/");
        assert_eq!(api_base("127.0.0.1:5000"), "http://127.0.0.1:5000/v2/");
    }

    #[test]
    fn servers_normalize_to_hosts() {
        assert_eq!(normalize_server("https://index.docker.io/v1/").unwrap(), "docker.io");
        assert_eq!(normalize_server("").unwrap(), "docker.io");
        assert_eq!(normalize_server("GHCR.io/").unwrap(), "ghcr.io");
        assert_eq!(normalize_server("localhost:5000").unwrap(), "localhost:5000");
        assert!(normalize_server("bad host").is_err());
        assert!(normalize_server("-x").is_err());
    }

    #[test]
    fn login_passes_the_secret_on_stdin_only() {
        let wslc = Backend { kind: EngineKind::Wslc, exe: "wslc.exe".into(), prefix: Vec::new() };
        let args = wslc.login_args("ghcr.io", "me");
        assert_eq!(args, ["registry", "login", "--username", "me", "--password-stdin", "ghcr.io"]);
        let docker = Backend { kind: EngineKind::Docker, exe: "docker.exe".into(), prefix: Vec::new() };
        assert_eq!(docker.login_args(DOCKER_HUB, "me"), ["login", "--username", "me", "--password-stdin"]);
    }

    #[test]
    fn provider_clis_sign_in_to_their_registries() {
        assert_eq!(sign_in_cli("ghcr.io"), Some(SignInCli::GitHub));
        assert_eq!(sign_in_cli("contoso.azurecr.io"), Some(SignInCli::Azure));
        assert_eq!(sign_in_cli("123456789012.dkr.ecr.eu-west-1.amazonaws.com"), Some(SignInCli::Aws));
        assert_eq!(sign_in_cli("public.ecr.aws"), Some(SignInCli::Aws));
        assert_eq!(sign_in_cli("us-central1-docker.pkg.dev"), Some(SignInCli::Google));
        assert_eq!(sign_in_cli("eu.gcr.io"), Some(SignInCli::Google));
        assert_eq!(sign_in_cli(DOCKER_HUB), None);
        assert_eq!(sign_in_cli("localhost:5000"), None);
        assert_eq!(sign_in_cli("evil.azurecr.io.example.com"), None);
    }

    #[test]
    fn provider_tokens_come_with_the_username_each_registry_expects() {
        let (args, user) = token_command(SignInCli::Azure, "contoso.azurecr.io").unwrap();
        assert_eq!((args[3].as_str(), user), ("contoso", "00000000-0000-0000-0000-000000000000"));
        let (args, user) = token_command(SignInCli::Aws, "123456789012.dkr.ecr.eu-west-1.amazonaws.com").unwrap();
        assert_eq!((args, user), (["ecr", "get-login-password", "--region", "eu-west-1"].map(String::from).to_vec(), "AWS"));
        assert_eq!(token_command(SignInCli::Aws, "public.ecr.aws").unwrap().0[0], "ecr-public");
        assert_eq!(token_command(SignInCli::Google, "gcr.io").unwrap().1, "oauth2accesstoken");
    }

    #[test]
    fn docker_config_lists_auth_servers() {
        let config = r#"{"auths":{"https://index.docker.io/v1/":{},"ghcr.io":{"auth":"x"}},"credsStore":"desktop"}"#;
        assert_eq!(docker_config_servers(config), ["docker.io", "ghcr.io"]);
    }
}
