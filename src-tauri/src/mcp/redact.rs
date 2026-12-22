//! Keeps secrets out of what agents read, with the same masking as the Diagnostics call log:
//! secret-looking keys and flags, token-shaped values, and passwords in URLs. Inspect output also
//! masks every environment value, since containers commonly carry credentials there.

use serde_json::Value;

use crate::telemetry::{looks_like_token, redact_assignment, secretish};

pub const MASK: &str = "••••";

/// A JSON key whose string value is a secret. Plain `key` (a network or volume key in the app
/// model) and image authors aren't.
pub(crate) fn secret_key(key: &str) -> bool {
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
    // `addr=nas,username=bob,password=x` (mount options and the like): each assignment on its own.
    if word.contains([',', ';', '\n']) {
        let mut out = String::with_capacity(word.len());
        let mut rest = word;
        while let Some(at) = rest.find([',', ';', '\n']) {
            out.push_str(&redact_assignment(&rest[..at]));
            out.push_str(&rest[at..at + 1]);
            rest = &rest[at + 1..];
        }
        out.push_str(&redact_assignment(rest));
        return out;
    }
    redact_assignment(word)
}

/// A build step as image history records it, with every build argument and environment value
/// hidden: `RUN |2 A=x B=y sh -c …` and `ENV A=x B=y` (or `ENV A x`) and `ARG A=x`.
pub fn build_step(step: &str) -> String {
    let words: Vec<&str> = step.split(' ').collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    // Assignments still to mask after `|N`, or every one to the end after ENV/ARG.
    let mut args_left = 0usize;
    let mut instruction: Option<&str> = None;
    let mut quote: Option<char> = None;
    let mut first = true;
    for word in words {
        if let Some(q) = quote {
            if word.ends_with(q) {
                quote = None;
            }
            continue;
        }
        if word.is_empty() {
            out.push(String::new());
            continue;
        }
        let begins = first || out.iter().rev().find(|w| !w.is_empty()).is_some_and(|w| w == "#(nop)");
        first = false;
        if begins && (word == "ENV" || word == "ARG") {
            instruction = Some(word);
            out.push(word.to_string());
            continue;
        }
        if let Some(n) = word.strip_prefix('|').and_then(|n| n.parse::<usize>().ok()) {
            args_left = n;
            out.push(word.to_string());
            continue;
        }
        let masking = args_left > 0 || instruction.is_some();
        match word.split_once('=') {
            Some((name, value)) if masking => {
                args_left = args_left.saturating_sub(1);
                if let Some(q) = value.chars().next().filter(|c| *c == '"' || *c == '\'')
                    && (value.len() == 1 || !value.ends_with(q))
                {
                    quote = Some(q);
                }
                out.push(format!("{name}={MASK}"));
            }
            // Legacy `ENV NAME value with spaces`: everything after the name is the value.
            None if instruction == Some("ENV") => {
                out.push(word.to_string());
                out.push(MASK.to_string());
                return out.join(" ");
            }
            _ => {
                args_left = 0;
                instruction = None;
                out.push(word.to_string());
            }
        }
    }
    out.join(" ")
}

/// One line of text, such as a log line: `API_KEY=x`, `--password x`, `Authorization: Bearer x`,
/// `"token": "x"`, raw tokens and URL passwords are masked; everything else is left as it was.
pub fn line(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut mask_next = false;
    let mut command = CommandSecrets::default();
    for word in text.split(' ') {
        if word.is_empty() {
            out.push(String::new());
            continue;
        }
        let lower = word.to_ascii_lowercase();
        if lower == "bearer" || lower == "basic" {
            out.push(word.to_string());
            mask_next = true;
            continue;
        }
        if mask_next {
            out.push(MASK.to_string());
            mask_next = false;
            continue;
        }
        match command.word(word, MASK) {
            Word::Drop => continue,
            Word::Mask(masked) => {
                out.push(masked);
                continue;
            }
            Word::Keep => {}
        }
        let key = lower.trim_end_matches(':').trim_matches(|c: char| c == '"' || c == '\'');
        if lower.ends_with(':') && secret_key(key) {
            out.push(word.to_string());
            mask_next = true;
            continue;
        }
        out.push(mask_word(word));
    }
    out.join(" ")
}

/// What `CommandSecrets` does with a word.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Word {
    Keep,
    /// Show this instead.
    Mask(String),
    /// The rest of a quoted value already masked: leave it out.
    Drop,
}

/// Programs that take a password as `-p<password>`.
const MYSQL_TOOLS: &[&str] = &[
    "mysql", "mysqladmin", "mysqldump", "mysqlimport", "mysqlshow", "mysqlcheck", "mysqlpump", "mysqlsh", "mariadb", "mariadb-admin", "mariadb-dump", "mariadb-check",
    "mariadb-import", "mariadb-show",
];

/// A name that ends like a secret's: `SMTP_PASS`, `DB_PWD`, `API_TOKEN`, `SIGNING_KEY`.
pub(crate) fn secret_name(name: &str) -> bool {
    let n = name.trim_matches(['"', '\'']).to_ascii_lowercase();
    !matches!(n.as_str(), "key" | "keys" | "bypass" | "compass")
        && ["pass", "pwd", "passwd", "password", "secret", "token", "key"].iter().any(|s| n.ends_with(s))
}

/// A flag whose value is a secret: `--requirepass`, `--password`, `--auth-token`, `--api-key`.
/// `--password-stdin` and `--authfile` name where a secret is, not the secret.
pub(crate) fn secret_flag(flag: &str) -> bool {
    let name = flag.trim_start_matches('-').to_ascii_lowercase();
    flag.starts_with('-')
        && ["pass", "auth", "secret", "token", "key"].iter().any(|s| name.contains(s))
        && !["passive", "author", "bypass"].iter().any(|s| name.contains(s))
        && !["stdin", "file", "path", "dir"].iter().any(|s| name.ends_with(s))
}

/// A port mapping or number, as `-p8080:80` is for `docker run`.
fn port_like(value: &str) -> bool {
    let v = ["/tcp", "/udp", "/sctp"].iter().find_map(|s| value.strip_suffix(s)).unwrap_or(value);
    v.starts_with(|c: char| c.is_ascii_digit() || c == '[') && v.chars().all(|c| c.is_ascii_digit() || ":.-[]".contains(c))
}

/// A value that isn't a secret itself: empty, already masked, or a variable like `$PW` or `${PW}`.
fn reference_or_masked(value: &str, mask: &str) -> bool {
    let v = value.trim_matches(['"', '\'']);
    v.is_empty() || v == mask || v.starts_with("${") || (v.starts_with('$') && v[1..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// Command-line secrets that depend on the words before them, read one word at a time:
/// `--requirepass x`, `--password=x`, `redis-cli -a x`, `mysql -px` and `ENV DB_PASS x`.
#[derive(Default)]
pub(crate) struct CommandSecrets {
    /// Each word is a whole argument (an argument list), so quotes don't span words.
    pub(crate) args: bool,
    redis_cli: bool,
    mysql: bool,
    mask_next: bool,
    after_env: bool,
    quote: Option<char>,
}

impl CommandSecrets {
    fn masked(&mut self, value: &str, mask: &str) -> String {
        match value.chars().next().filter(|c| *c == '"' || *c == '\'') {
            // `"x",` keeps what follows its closing quote.
            Some(q) if value.len() >= 2 && value[1..].contains(q) => {
                let end = 1 + value[1..].find(q).unwrap_or_default();
                format!("{q}{mask}{q}{}", &value[end + 1..])
            }
            Some(q) if !self.args => {
                self.quote = Some(q);
                format!("{q}{mask}{q}")
            }
            _ => mask.to_string(),
        }
    }

    pub(crate) fn word(&mut self, word: &str, mask: &str) -> Word {
        if let Some(q) = self.quote {
            if word.contains(q) {
                self.quote = None;
            }
            return Word::Drop;
        }
        if word.is_empty() {
            return Word::Keep;
        }
        // A word as it appears in a JSON or YAML list: `"-a",`.
        let bare = word.trim_matches(['"', '\'', ',', '[', ']']);
        let after_env = std::mem::take(&mut self.after_env);
        if std::mem::take(&mut self.mask_next) && !bare.starts_with('-') {
            return if reference_or_masked(bare, mask) { Word::Keep } else { Word::Mask(self.masked(word, mask)) };
        }
        if after_env && !word.contains('=') && secret_name(bare) {
            self.mask_next = true;
            return Word::Keep;
        }
        if bare.eq_ignore_ascii_case("ENV") {
            self.after_env = true;
            return Word::Keep;
        }
        let program = bare.rsplit(['/', '\\']).next().unwrap_or(bare).to_ascii_lowercase();
        let program = program.strip_suffix(".exe").unwrap_or(&program);
        if program == "redis-cli" {
            self.redis_cli = true;
            return Word::Keep;
        }
        if MYSQL_TOOLS.contains(&program) {
            self.mysql = true;
            return Word::Keep;
        }
        if self.redis_cli && bare == "-a" {
            self.mask_next = true;
            return Word::Keep;
        }
        // Outside a MySQL command, `-p8080:80` is a port and `-pthread` or `-print` an ordinary flag.
        if let Some(value) = word.strip_prefix("-p").filter(|v| !v.is_empty() && !v.starts_with('-'))
            && (self.mysql || !(port_like(value) || value.chars().all(|c| c.is_ascii_lowercase())))
        {
            return if reference_or_masked(value, mask) { Word::Keep } else { Word::Mask(format!("-p{}", self.masked(value, mask))) };
        }
        if !word.starts_with('-') {
            return Word::Keep;
        }
        match word.split_once('=') {
            Some((flag, value)) if secret_flag(flag) => {
                if reference_or_masked(value, mask) {
                    Word::Keep
                } else {
                    Word::Mask(format!("{flag}={}", self.masked(value, mask)))
                }
            }
            None if secret_flag(word) => {
                self.mask_next = true;
                Word::Keep
            }
            _ => Word::Keep,
        }
    }
}

fn is_env(key: &str) -> bool {
    key.eq_ignore_ascii_case("env") || key.eq_ignore_ascii_case("environment")
}

fn is_command(key: &str) -> bool {
    // Podman's `CreateCommand` (and any other `…Command`) is the full command line the container was
    // created with, `--env KEY=value` and all. A healthcheck's `Test` is a command too.
    ["cmd", "args", "entrypoint", "test"].iter().any(|k| key.eq_ignore_ascii_case(k)) || key.to_ascii_lowercase().ends_with("command")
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
    let mut command = CommandSecrets { args: true, ..CommandSecrets::default() };
    let mut env_next = false;
    for item in items {
        let Value::String(s) = item else { continue };
        if env_next {
            *s = mask_env_entry(s);
            env_next = false;
        } else if ENV_FLAGS.contains(&s.as_str()) {
            env_next = true;
        } else if let Some(entry) = s.strip_prefix("--env=").or_else(|| s.strip_prefix("-e=")) {
            *s = format!("{}={}", &s[..s.len() - entry.len() - 1], mask_env_entry(entry));
        } else {
            match command.word(s, MASK) {
                Word::Mask(masked) => *s = masked,
                Word::Drop => *s = MASK.into(),
                Word::Keep => *s = line(s),
            }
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
    fn option_lists_mask_each_assignment() {
        let mut value = json!({ "Options": { "type": "cifs", "o": "addr=nas,username=bob,password=hunter2;token=t0k\nsecret=s" } });
        json(&mut value);
        assert_eq!(value["Options"]["o"], "addr=nas,username=bob,password=••••;token=••••\nsecret=••••");
        assert_eq!(line(r#"{"token":"abc123","user":"ana"}"#), r#"{"token":••••"#, "JSON pairs still mask as before");
    }

    #[test]
    fn build_steps_hide_build_arguments_and_environment_values() {
        assert_eq!(build_step("RUN |2 DB_PW=x API=y /bin/sh -c make a=b"), "RUN |2 DB_PW=•••• API=•••• /bin/sh -c make a=b");
        assert_eq!(build_step("|1 DB_PW=x /bin/sh -c echo"), "|1 DB_PW=•••• /bin/sh -c echo");
        assert_eq!(build_step("ENV SMTP_PW=x PORT=80"), "ENV SMTP_PW=•••• PORT=••••");
        assert_eq!(build_step(r#"ENV GREETING="hello world" MODE=prod"#), "ENV GREETING=•••• MODE=••••");
        assert_eq!(build_step("/bin/sh -c #(nop)  ENV SMTP_PW=x"), "/bin/sh -c #(nop)  ENV SMTP_PW=••••");
        assert_eq!(build_step("ENV SMTP_PW hunter2 and more"), "ENV SMTP_PW ••••");
        assert_eq!(build_step("ARG VERSION=1.2"), "ARG VERSION=••••");
        assert_eq!(build_step("ARG VERSION"), "ARG VERSION");
        assert_eq!(build_step("RUN echo ENV=x"), "RUN echo ENV=x", "only instructions and build arguments are masked");
        assert_eq!(build_step("COPY . /app"), "COPY . /app");
    }

    #[test]
    fn password_flags_of_every_shape() {
        assert_eq!(line("redis-server --requirepass s3cret --port 6379"), "redis-server --requirepass •••• --port 6379");
        assert_eq!(line("redis-cli -a s3cret ping"), "redis-cli -a •••• ping");
        assert_eq!(line("/usr/local/bin/redis-cli -h cache -a s3cret"), "/usr/local/bin/redis-cli -h cache -a ••••");
        assert_eq!(line("mysqladmin ping -pS3cret"), "mysqladmin ping -p••••");
        assert_eq!(line("mysql -u root -pSecret shop"), "mysql -u root -p•••• shop");
        assert_eq!(line("mysql -u root -psecret"), "mysql -u root -p••••", "in a MySQL command any -p value is a password");
        assert_eq!(line("SMTP_PASS: hunter2"), "SMTP_PASS: ••••");
        assert_eq!(line("DB_PWD=hunter2 MAIL_PASS=x"), "DB_PWD=•••• MAIL_PASS=••••");
        assert_eq!(line("ENV DB_PASS hunter2"), "ENV DB_PASS ••••");
        assert_eq!(line("app --password=hunter2 --auth-token t0k"), "app --password=•••• --auth-token ••••");
        assert_eq!(line(r#"redis-server --requirepass "two words" --port 1"#), r#"redis-server --requirepass "••••" --port 1"#);
        // Ordinary flags stay readable.
        assert_eq!(line("docker run -p 8080:80 -p8443:443 --keep-alive nginx"), "docker run -p 8080:80 -p8443:443 --keep-alive nginx");
        assert_eq!(line("ls -a /data && gcc -pthread x.c"), "ls -a /data && gcc -pthread x.c");
        assert_eq!(line("docker login --password-stdin ghcr.io"), "docker login --password-stdin ghcr.io");
        assert_eq!(line("ENV PORT 8080"), "ENV PORT 8080");
        assert_eq!(line("mysql -pS3cret"), "mysql -p••••");
        assert_eq!(line("mysql -p$MYSQL_ROOT_PASSWORD"), "mysql -p$MYSQL_ROOT_PASSWORD");
    }

    #[test]
    fn argument_lists_mask_password_flags() {
        let mut value = json!({
            "Cmd": ["redis-server", "--requirepass", "s3cret"],
            "Healthcheck": { "Test": ["CMD", "redis-cli", "-a", "s3cret", "ping"] },
            "Entrypoint": ["mysqld", "--port", "3306"],
            "Args": ["mysql", "-u", "root", "-pSecret"]
        });
        json(&mut value);
        assert_eq!(value["Cmd"], json!(["redis-server", "--requirepass", "••••"]));
        assert_eq!(value["Healthcheck"]["Test"], json!(["CMD", "redis-cli", "-a", "••••", "ping"]));
        assert_eq!(value["Entrypoint"], json!(["mysqld", "--port", "3306"]));
        assert_eq!(value["Args"], json!(["mysql", "-u", "root", "-p••••"]));
    }

    #[test]
    fn app_model_keys_are_not_secrets() {
        let mut value = json!({ "networks": [{ "key": "default", "name": "shop_default" }], "environment": { "TOKEN": "x" } });
        json(&mut value);
        assert_eq!(value["networks"][0]["key"], "default");
        assert_eq!(value["environment"]["TOKEN"], "••••");
    }
}
