//! Keeps secrets out of what agents read, with the same masking as the Diagnostics call log:
//! secret-looking keys and flags, token-shaped values, and passwords in URLs. Inspect output also
//! masks every environment value, since containers commonly carry credentials there.

use serde_json::Value;

use crate::telemetry::{SECRET_FLAGS, looks_like_token, redact_assignment, secretish};

pub const MASK: &str = "••••";

/// A JSON key whose string value is a secret. Plain `key` (a network or volume key in the app
/// model) and image authors aren't.
fn secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    secretish(&k) && k != "key" && k != "keys" && !k.ends_with("author") && !k.ends_with("authors")
}

/// `scheme://user:password@host` → `scheme://user:••••@host`.
fn mask_url_password(word: &str) -> Option<String> {
    let start = word.find("://")? + 3;
    let rest = &word[start..];
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let at = authority.rfind('@')?;
    let colon = authority[..at].find(':')?;
    Some(format!("{}{}:{MASK}{}", &word[..start], &authority[..colon], &rest[at..]))
}

/// `"password":"x"` and `password:x` → the key with a masked value.
fn mask_colon_pair(word: &str) -> Option<String> {
    let (key, value) = word.split_once(':')?;
    let bare = key.trim_matches(|c: char| c == '"' || c == '\'' || c == '{' || c == ',');
    (!value.is_empty() && !value.starts_with("//") && secret_key(bare)).then(|| format!("{key}:{MASK}"))
}

fn mask_word(word: &str) -> String {
    if let Some(masked) = mask_url_password(word) {
        return redact_assignment(&masked);
    }
    if let Some(masked) = mask_colon_pair(word) {
        return masked;
    }
    redact_assignment(word)
}

/// One line of text, such as a log line: `API_KEY=x`, `--password x`, `Authorization: Bearer x`,
/// `"token": "x"`, raw tokens and URL passwords are masked; everything else is left as it was.
pub fn line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut mask_next = false;
    for (i, word) in text.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if word.is_empty() {
            continue;
        }
        let lower = word.to_ascii_lowercase();
        if lower == "bearer" || lower == "basic" {
            out.push_str(word);
            mask_next = true;
            continue;
        }
        if mask_next {
            out.push_str(MASK);
            mask_next = false;
            continue;
        }
        let key = lower.trim_end_matches(':').trim_matches(|c: char| c == '"' || c == '\'');
        if SECRET_FLAGS.contains(&word) || (lower.ends_with(':') && secret_key(key)) {
            out.push_str(word);
            mask_next = true;
            continue;
        }
        out.push_str(&mask_word(word));
    }
    out
}

fn is_env(key: &str) -> bool {
    key.eq_ignore_ascii_case("env") || key.eq_ignore_ascii_case("environment")
}

fn is_command(key: &str) -> bool {
    // Podman's `CreateCommand` (and any other `…Command`) is the full command line the container was
    // created with, `--env KEY=value` and all.
    ["cmd", "args", "entrypoint"].iter().any(|k| key.eq_ignore_ascii_case(k)) || key.to_ascii_lowercase().ends_with("command")
}

/// Flags whose value is an environment variable, masked whatever its name.
const ENV_FLAGS: &[&str] = &["-e", "--env"];

/// `NAME=value` → `NAME=••••`, keeping only the name.
fn mask_env_entry(entry: &str) -> String {
    match entry.split_once('=') {
        Some((name, _)) => format!("{name}={MASK}"),
        None => entry.to_string(),
    }
}

/// An argument list with the value after `--password` and the like masked, and every environment
/// value given with `-e`/`--env` masked as `Env` is.
fn mask_args(items: &mut [Value]) {
    let mut mask_next = false;
    let mut env_next = false;
    for item in items {
        let Value::String(s) = item else { continue };
        if mask_next {
            *s = MASK.into();
            mask_next = false;
        } else if env_next {
            *s = mask_env_entry(s);
            env_next = false;
        } else if SECRET_FLAGS.contains(&s.as_str()) {
            mask_next = true;
        } else if ENV_FLAGS.contains(&s.as_str()) {
            env_next = true;
        } else if let Some(entry) = s.strip_prefix("--env=").or_else(|| s.strip_prefix("-e=")) {
            *s = format!("{}={}", &s[..s.len() - entry.len() - 1], mask_env_entry(entry));
        } else {
            *s = line(s);
        }
    }
}

/// Masks secrets anywhere in a tool result. Environment values are all masked: inspect output is
/// the only place they appear, and their names are enough to reason about configuration.
pub fn json(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                match child {
                    Value::Array(items) if is_env(key) => {
                        for item in items.iter_mut() {
                            if let Value::String(s) = item {
                                *s = mask_env_entry(s);
                            }
                        }
                    }
                    Value::Object(vars) if is_env(key) => {
                        for v in vars.values_mut() {
                            *v = Value::String(MASK.into());
                        }
                    }
                    Value::Array(items) if is_command(key) => mask_args(items),
                    Value::String(s) if secret_key(key) && !s.is_empty() => *s = MASK.into(),
                    _ => json(child),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(json),
        Value::String(s) if looks_like_token(s) => *s = MASK.into(),
        Value::String(s) if s.contains(['=', ':', ' ']) => *s = line(s),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn podman_create_commands_mask_environment_values() {
        let mut value = json!({
            "Config": {
                "CreateCommand": ["podman", "run", "-d", "--env", "DB_PW=hunter2", "-e", "STRIPE=sk_live_abc", "--env=PORT=8080", "--name", "api", "shop/api"],
                "Env": ["DB_PW=hunter2"]
            }
        });
        json(&mut value);
        let create: Vec<&str> = value["Config"]["CreateCommand"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(create, ["podman", "run", "-d", "--env", "DB_PW=••••", "-e", "STRIPE=••••", "--env=PORT=••••", "--name", "api", "shop/api"]);
        assert!(!value.to_string().contains("hunter2") && !value.to_string().contains("sk_live"));
    }

    #[test]
    fn log_lines_mask_secrets_and_keep_the_rest() {
        assert_eq!(line("connecting with DB_PASSWORD=hunter2 to db:5432"), "connecting with DB_PASSWORD=•••• to db:5432");
        assert_eq!(line("Authorization: Bearer eyJhbGciOi.x.y"), "Authorization: Bearer ••••");
        assert_eq!(line(r#"{"token":"abc123","user":"ana"}"#), r#"{"token":••••"#);
        assert_eq!(line("api_key: s3cr3t"), "api_key: ••••");
        assert_eq!(line("pushing with ghp_abcdefghijkl"), "pushing with ••••");
        assert_eq!(line("login --password p4ss --user ana"), "login --password •••• --user ana");
        assert_eq!(line("dsn=postgres://app:pw@db:5432/shop ok"), "dsn=postgres://app:••••@db:5432/shop ok");
        assert_eq!(line("GET https://app:pw@example.com/x 200"), "GET https://app:••••@example.com/x 200");
        assert_eq!(line("listening on http://0.0.0.0:8080  (pid 7)"), "listening on http://0.0.0.0:8080  (pid 7)");
        assert_eq!(line("cache key: users:42 hit"), "cache key: users:42 hit", "a plain `key` isn't a secret");
    }

    #[test]
    fn inspect_output_masks_every_env_value_and_secret_fields() {
        let mut value = json!({
            "Id": "abc",
            "Config": {
                "Env": ["PORT=8080", "API_KEY=s3cr3t", "PATH=/usr/bin"],
                "Cmd": ["serve", "--token", "t0k3n", "--port", "80"],
                "Labels": { "com.example.api-token": "x", "org.opencontainers.image.authors": "Ana", "tier": "web" },
                "Image": "nginx:latest"
            },
            "HostConfig": { "Binds": ["C:\\data:/data"] },
            "Auth": { "Password": "pw", "Username": "ana" },
            "Note": "ghp_abcdefghijkl"
        });
        json(&mut value);
        assert_eq!(value["Config"]["Env"], json!(["PORT=••••", "API_KEY=••••", "PATH=••••"]));
        assert_eq!(value["Config"]["Cmd"], json!(["serve", "--token", "••••", "--port", "80"]));
        assert_eq!(value["Config"]["Labels"]["com.example.api-token"], "••••");
        assert_eq!(value["Config"]["Labels"]["org.opencontainers.image.authors"], "Ana");
        assert_eq!(value["Config"]["Labels"]["tier"], "web");
        assert_eq!(value["Config"]["Image"], "nginx:latest");
        assert_eq!(value["HostConfig"]["Binds"], json!(["C:\\data:/data"]));
        assert_eq!(value["Auth"]["Password"], "••••");
        assert_eq!(value["Note"], "••••");
        assert!(!value.to_string().contains("s3cr3t") && !value.to_string().contains("t0k3n"));
    }

    #[test]
    fn app_model_keys_are_not_secrets() {
        let mut value = json!({ "networks": [{ "key": "default", "name": "shop_default" }], "environment": { "TOKEN": "x" } });
        json(&mut value);
        assert_eq!(value["networks"][0]["key"], "default");
        assert_eq!(value["environment"]["TOKEN"], "••••");
    }
}
