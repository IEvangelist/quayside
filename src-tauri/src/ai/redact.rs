//! Redaction for everything Quayside sends to an AI provider. It runs on the text of every fact
//! before a request is built, so the preview shows exactly what leaves the machine. It errs toward
//! hiding: a masked harmless value costs a little context, a leaked key costs a rotation.
//!
//! Masked values read `[redacted]`. The patterns extend the Diagnostics call-log masking
//! (`telemetry::redact_command`) from command lines to free text: logs, compose files and trace
//! output.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::mcp::redact::{CommandSecrets, Word, secret_name};

/// What a hidden value is replaced with. Suggest a Fix maps it back when applying an edit.
pub const MASK: &str = "[redacted]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redacted {
    pub text: String,
    /// How many values were hidden.
    pub count: usize,
}

type Replace = fn(&Captures) -> Option<String>;

struct Rule {
    re: Regex,
    /// The replacement for a match, or `None` to leave it as written.
    replace: Replace,
}

fn rule(pattern: &str, replace: Replace) -> Rule {
    Rule { re: Regex::new(pattern).expect("redaction pattern"), replace }
}

/// A value that isn't a secret itself: empty, already masked, or a variable reference like `${DB_PASSWORD}`.
fn harmless(value: &str) -> bool {
    let v = value.trim_matches(['"', '\'']).trim();
    v.is_empty() || v == MASK || v.starts_with("${") || (v.starts_with('$') && v[1..].chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// `"value"` stays quoted: `"[redacted]"`.
fn masked_like(value: &str) -> String {
    match value.chars().next() {
        Some(q @ ('"' | '\'')) if value.len() >= 2 && value.ends_with(q) => format!("{q}{MASK}{q}"),
        _ => MASK.to_string(),
    }
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        // PEM private keys, whole block (or to the end, when cut off).
        rule(r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)", |_| Some(MASK.into())),
        // Authorization headers keep their scheme: `Authorization: Bearer [redacted]`.
        rule(r#"(?i)\b((?:proxy-)?authorization)([ \t]*[:=][ \t]*)["']?(?:(bearer|basic|token|digest|negotiate|ntlm)[ \t]+)?[^\s"',;]+"#, |c| {
            let scheme = c.get(3).map(|m| format!("{} ", m.as_str())).unwrap_or_default();
            Some(format!("{}{}{scheme}{MASK}", &c[1], &c[2]))
        }),
        rule(r"(?im)\b(set-cookie|cookie)([ \t]*:[ \t]*)[^\r\n]+", |c| Some(format!("{}{}{MASK}", &c[1], &c[2]))),
        // Credentials in URLs: `https://user:pass@host`, `https://<token>@host`.
        rule(r"(?i)\b([a-z][a-z0-9+.\-]*://)([^\s/?#@]+)@", |c| {
            let userinfo = &c[2];
            (userinfo.contains(':') || userinfo.len() >= 16).then(|| format!("{}{MASK}@", &c[1]))
        }),
        // Secret-looking query parameters, including Azure SAS signatures.
        rule(r#"(?i)([?&][a-z0-9_.\-]*?(?:token|key|secret|sig|signature|password|passwd|pwd|auth|code|credential|session)[a-z0-9_.\-]*=)([^&#;\s"']+)"#, |c| {
            (!harmless(&c[2])).then(|| format!("{}{MASK}", &c[1]))
        }),
        // Tokens recognizable by their shape alone.
        rule(
            concat!(
                r"\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|glpat-[A-Za-z0-9_\-]{20,}",
                r"|(?:AKIA|ASIA|AGPA|AIDA|AROA|ANPA|ANVA|AIPA)[0-9A-Z]{16}|xox[abposr]-[A-Za-z0-9\-]{10,}",
                r"|sk-[A-Za-z0-9_\-]{20,}|AIza[0-9A-Za-z_\-]{35}|[rs]k_(?:live|test)_[0-9A-Za-z]{16,}",
                r"|npm_[A-Za-z0-9]{36}|hf_[A-Za-z0-9]{30,}",
                r"|eyJ[A-Za-z0-9_\-]{5,}\.[A-Za-z0-9_\-]{5,}\.[A-Za-z0-9_\-]{5,})\b",
            ),
            |_| Some(MASK.into()),
        ),
        // Connection strings: `AccountKey=…;`, `Password=…;`, `SharedAccessSignature=…`.
        rule(r#"(?i)\b(AccountKey|SharedAccessKey|SharedAccessSignature|SharedSecret|Password|Pwd|AccessKey|ClientSecret)([ \t]*=[ \t]*)([^;"'\s]+)"#, |c| {
            (!harmless(&c[3])).then(|| format!("{}{}{MASK}", &c[1], &c[2]))
        }),
        // Command-line secrets: `--password x`, `--token=x`. `--password-stdin` takes no value.
        rule(r#"(?i)(--?(?:password|passwd|token|secret|api-key|apikey|access-key|client-secret|registry-token|identity-token|pat)\b)([ \t]+|=)("[^"]*"|'[^']*'|[^\s"']+)"#, |c| {
            (!harmless(&c[3]) && !c[3].starts_with('-')).then(|| format!("{}{}{}", &c[1], &c[2], masked_like(&c[3])))
        }),
        // Environment values on command lines: `-e NAME=value`, `--env=NAME=value`.
        rule(r#"(^|\s)(-e|--env)([ \t]+|=)([A-Za-z_][A-Za-z0-9_]*)=("[^"]*"|'[^']*'|\S+)"#, |c| {
            (!harmless(&c[5])).then(|| format!("{}{}{}{}={MASK}", &c[1], &c[2], &c[3], &c[4]))
        }),
        // `key = value` and `key: value` where the key names a secret (JSON, YAML, logfmt, .env).
        rule(
            concat!(
                r#"(?i)(["']?[A-Za-z0-9_.\-]*(?:password|passwd|pwd|passphrase|secret|token|api[_\-]?key|apikey|access[_\-]?key"#,
                r#"|private[_\-]?key|client[_\-]?secret|credentials?|connection[_\-]?string|conn[_\-]?str|auth|sas)[A-Za-z0-9_.\-]*["']?)"#,
                r#"([ \t]*[=:][ \t]*)("[^"\r\n]*"|'[^'\r\n]*'|\[redacted\]|[^\s,;&"'}\]]+)"#,
            ),
            |c| {
                // "author" and "authority" aren't secrets (nor is a header already masked above).
                if c[1].to_ascii_lowercase().contains("author") || harmless(&c[3]) {
                    return None;
                }
                Some(format!("{}{}{}", &c[1], &c[2], masked_like(&c[3])))
            },
        ),
        // Keys that end like a secret's name: `SMTP_PASS: x`, `DB_PWD=x`, `SIGNING_KEY = x`.
        rule(
            r#"(?i)(["']?\b[A-Za-z0-9_.\-]*(?:pass|pwd|passwd|password|secret|token|key)["']?)([ \t]*[=:][ \t]*)("[^"\r\n]*"|'[^'\r\n]*'|\[redacted\]|[^\s,;&"'}\]]+)"#,
            |c| (secret_name(&c[1]) && !harmless(&c[3])).then(|| format!("{}{}{}", &c[1], &c[2], masked_like(&c[3]))),
        ),
    ]
});

/// Command-line secrets that depend on the words around them (`redis-cli -a x`, `mysql -px`,
/// `--requirepass x`, `ENV DB_PASS x`), read one line at a time the way the MCP server reads them.
fn mask_command_words(text: &str) -> (String, usize) {
    let mut count = 0;
    let lines: Vec<String> = text
        .split('\n')
        .map(|raw| {
            let (line, cr) = raw.strip_suffix('\r').map_or((raw, ""), |l| (l, "\r"));
            let mut scan = CommandSecrets::default();
            let mut out: Vec<String> = Vec::new();
            for word in line.split(' ') {
                match scan.word(word, MASK) {
                    Word::Keep => out.push(word.to_string()),
                    Word::Mask(masked) => {
                        count += 1;
                        out.push(masked);
                    }
                    Word::Drop => {}
                }
            }
            format!("{}{cr}", out.join(" "))
        })
        .collect();
    (lines.join("\n"), count)
}

/// The home folder, so paths read `~\src\shop` rather than naming the user.
static HOME: LazyLock<Option<String>> = LazyLock::new(|| std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok().filter(|h| h.len() > 3));

/// Hides secrets in free text: logs, errors, commands, trace output.
pub fn redact(text: &str) -> Redacted {
    redact_with_home(text, HOME.as_deref())
}

pub fn redact_with_home(text: &str, home: Option<&str>) -> Redacted {
    let mut out = text.to_string();
    let mut count = 0;
    for rule in RULES.iter() {
        if !rule.re.is_match(&out) {
            continue;
        }
        let replaced = rule.re.replace_all(&out, |c: &Captures| match (rule.replace)(c) {
            Some(masked) => {
                count += 1;
                masked
            }
            None => c[0].to_string(),
        });
        out = replaced.into_owned();
    }
    if out.contains(' ') {
        let (masked, words) = mask_command_words(&out);
        out = masked;
        count += words;
    }
    if let Some(home) = home {
        out = replace_home(&out, home);
    }
    Redacted { text: out, count }
}

fn replace_home(text: &str, home: &str) -> String {
    let home = home.trim_end_matches(['\\', '/']);
    let lower = text.to_lowercase();
    let needle = home.to_lowercase();
    // Lowercasing can change lengths outside ASCII; then only an exact match is replaced.
    if lower.len() != text.len() || needle.len() != home.len() {
        return text.replace(home, "~");
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(i) = lower[at..].find(&needle) {
        let start = at + i;
        let end = start + needle.len();
        let boundary = text[end..].chars().next().is_none_or(|c| matches!(c, '\\' | '/' | '"' | '\'' | ':' | ';') || c.is_whitespace());
        out.push_str(&text[at..start]);
        out.push_str(if boundary { "~" } else { &text[start..end] });
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

/// Masks every value under a compose file's `environment:` keys (block lists, block maps and
/// one-line forms), then applies `redact`. Keys stay, so the model still sees what's configured.
pub fn redact_compose(text: &str) -> Redacted {
    redact_compose_with_home(text, HOME.as_deref())
}

pub fn redact_compose_with_home(text: &str, home: Option<&str>) -> Redacted {
    let (masked, env_count) = mask_environment(text);
    let mut out = redact_with_home(&masked, home);
    out.count += env_count;
    out
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

static ENV_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)(environment|args)\s*:\s*(.*)$").unwrap());
static FLOW_ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"([A-Za-z_][A-Za-z0-9_.\-]*)\s*([=:])\s*("[^"]*"|'[^']*'|[^,\]}]+)"#).unwrap());

fn mask_environment(text: &str) -> (String, usize) {
    let mut count = 0;
    let mut block: Option<usize> = None;
    let lines: Vec<String> = text
        .split('\n')
        .map(|raw| {
            let (line, cr) = raw.strip_suffix('\r').map_or((raw, ""), |l| (l, "\r"));
            let content = !line.trim().is_empty() && !line.trim_start().starts_with('#');
            if let Some(base) = block
                && content
                && indent_of(line) <= base
            {
                block = None;
            }
            if let Some(c) = ENV_KEY.captures(line) {
                // Build args are mostly versions, so only secret-looking ones are masked (by `redact`).
                let is_env = &c[2] == "environment";
                let rest = c[3].trim();
                if rest.is_empty() || rest.starts_with('#') {
                    block = is_env.then(|| indent_of(line));
                    return format!("{line}{cr}");
                }
                if is_env && (rest.starts_with('[') || rest.starts_with('{')) {
                    let head = &line[..line.len() - c[3].len()];
                    let masked = FLOW_ITEM.replace_all(&c[3], |m: &Captures| {
                        if harmless(m[3].trim()) {
                            m[0].to_string()
                        } else {
                            count += 1;
                            format!("{}{}{}", &m[1], if &m[2] == "=" { "=" } else { ": " }, masked_like(m[3].trim()))
                        }
                    });
                    return format!("{head}{masked}{cr}");
                }
                return format!("{line}{cr}");
            }
            if block.is_some()
                && content
                && let Some(masked) = mask_env_entry(line)
            {
                count += 1;
                return format!("{masked}{cr}");
            }
            format!("{line}{cr}")
        })
        .collect();
    (lines.join("\n"), count)
}

/// `- NAME=value` → `- NAME=[redacted]`; `NAME: value` → `NAME: [redacted]`.
fn mask_env_entry(line: &str) -> Option<String> {
    let indent = &line[..indent_of(line)];
    let body = line.trim_start();
    if let Some(item) = body.strip_prefix('-') {
        let item = item.trim_start();
        let quote = item.chars().next().filter(|c| matches!(c, '"' | '\''));
        let inner = quote.map_or(item, |q| item.trim_start_matches(q).trim_end_matches(q));
        let (name, value) = inner.split_once('=')?;
        if harmless(value) {
            return None;
        }
        let q = quote.map(String::from).unwrap_or_default();
        return Some(format!("{indent}- {q}{name}={MASK}{q}"));
    }
    let (name, value) = body.split_once(':')?;
    let value = value.trim();
    let value = value.split(" #").next().unwrap_or(value).trim();
    // YAML aliases (`<<: *defaults`) aren't values.
    if harmless(value) || value.starts_with('*') || name.contains(' ') {
        return None;
    }
    Some(format!("{indent}{name}: {}", masked_like(value)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(text: &str) -> String {
        redact_with_home(text, None).text
    }

    fn hidden(text: &str, secret: &str) {
        let out = r(text);
        // Messages stay generic so a failing run never prints the secret.
        assert!(!out.contains(secret), "a secret leaked through redaction");
        assert!(out.contains(MASK), "nothing was masked");
    }

    #[test]
    fn github_tokens_of_every_kind() {
        for t in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_"] {
            let token = format!("{t}a1B2c3D4e5F6g7H8i9J0kLmN");
            hidden(&format!("fatal: auth failed for {token} at origin"), &token);
        }
        hidden("using github_pat_11ABCDEFG0123456789_abcdefghijklmnopqrstuvwxyz", "github_pat_11ABCDEFG0123456789_abcdefghijklmnopqrstuvwxyz");
        // Short lookalikes in prose stay.
        assert_eq!(r("the ghp_ prefix marks a classic token"), "the ghp_ prefix marks a classic token");
    }

    #[test]
    fn cloud_and_service_keys() {
        hidden("aws_access_key_id AKIAIOSFODNN7EXAMPLE configured", "AKIAIOSFODNN7EXAMPLE");
        hidden("export AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", "wJalrXUtnFEMI");
        hidden("OPENAI key sk-proj-abcdefghijklmnopqrstuvwxyz012345", "sk-proj-abcdefghijklmnopqrstuvwxyz012345");
        hidden("slack xoxb-123456789012-abcdefghijkl", "xoxb-123456789012-abcdefghijkl");
        hidden("google AIzaSyA1234567890abcdefghijklmnopqrstuv", "AIzaSyA1234567890abcdefghijklmnopqrstuv");
        hidden("npm_abcdefghijklmnopqrstuvwxyz0123456789 in .npmrc", "npm_abcdefghijklmnopqrstuvwxyz0123456789");
    }

    #[test]
    fn azure_connection_strings_keep_their_shape() {
        let out = r("DefaultEndpointsProtocol=https;AccountName=shop;AccountKey=Zm9vYmFyYmF6cXV4==;EndpointSuffix=core.windows.net");
        assert!(!out.contains("Zm9vYmFyYmF6cXV4"), "{out}");
        assert!(out.contains("AccountName=shop") && out.contains("AccountKey=[redacted]") && out.contains("EndpointSuffix=core.windows.net"), "{out}");
        hidden("Endpoint=sb://shop.servicebus.windows.net/;SharedAccessKeyName=root;SharedAccessKey=abc123def456=", "abc123def456");
        hidden("Server=db;Database=shop;User Id=sa;Password=Sup3r$ecret;", "Sup3r$ecret");
    }

    #[test]
    fn private_keys_and_jwts() {
        let out = r("key:\n-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA0Z3\nabc\n-----END RSA PRIVATE KEY-----\nnext");
        assert!(!out.contains("MIIEpAIBAAKCAQEA0Z3") && out.ends_with("next"), "{out}");
        hidden("-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA", "b3BlbnNzaC1rZXktdjEAAAAA");
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        hidden(&format!("token rejected: {jwt}"), "dozjgNryP4J3jVmNHl0w5N");
    }

    #[test]
    fn headers_urls_and_query_strings() {
        assert_eq!(r("> Authorization: Bearer abc.def.ghi\n> Accept: */*"), "> Authorization: Bearer [redacted]\n> Accept: */*");
        hidden("Proxy-Authorization: Basic dXNlcjpwYXNz", "dXNlcjpwYXNz");
        hidden("Cookie: session=abc123; theme=dark", "abc123");
        assert_eq!(r("pulling https://user:hunter2@registry.example.com/v2/"), "pulling https://[redacted]@registry.example.com/v2/");
        hidden("postgres://shop:s3cr3t@db:5432/shop", "s3cr3t");
        hidden("git clone https://x0123456789abcdefghij@github.com/o/r", "x0123456789abcdefghij");
        // Ordinary user names stay readable.
        assert_eq!(r("ssh://git@github.com/o/r"), "ssh://git@github.com/o/r");
        let out = r("GET https://shop.blob.core.windows.net/x?sv=2022&sig=AbC%2Bdef&se=2030 403");
        assert!(out.contains("sv=2022") && out.contains("sig=[redacted]") && !out.contains("AbC%2Bdef"), "{out}");
        hidden("callback?code=4f2a9c&state=x", "4f2a9c");
        hidden("https://api.example.com/v1?access_token=zzz111", "zzz111");
    }

    #[test]
    fn key_value_pairs_in_every_notation() {
        hidden("password=hunter2 user=bob", "hunter2");
        hidden("level=info msg=login api_key=0123abcd", "0123abcd");
        hidden(r#"{"user":"bob","password":"hunter2"}"#, "hunter2");
        assert!(r(r#"{"password":"hunter2"}"#).contains(r#""password":"[redacted]""#));
        hidden("DB_PASSWORD: hunter2", "hunter2");
        hidden("client_secret = 'abcdef'", "abcdef");
        hidden("secret=s3cr3t&next=1", "s3cr3t");
        hidden("token: abc123", "abc123");
        // Not secrets: references, empty values, authors, ordinary settings.
        assert_eq!(r("DB_PASSWORD: ${DB_PASSWORD}"), "DB_PASSWORD: ${DB_PASSWORD}");
        assert_eq!(r("password: $DB_PASS"), "password: $DB_PASS");
        assert_eq!(r("author: Jane"), "author: Jane");
        assert_eq!(r("password:\n  file: ./pw.txt"), "password:\n  file: ./pw.txt");
        assert_eq!(r("image: nginx:1.27 ports 8080:80"), "image: nginx:1.27 ports 8080:80");
    }

    #[test]
    fn command_lines() {
        hidden("docker login --password hunter2 ghcr.io", "hunter2");
        hidden("wslc login --token=abc123 ghcr.io", "abc123");
        assert_eq!(r("docker login --password-stdin ghcr.io"), "docker login --password-stdin ghcr.io");
        assert_eq!(
            r("docker run -e PORT=8080 --env=API_URL=http://api -e DEBUG=${DEBUG} nginx"),
            "docker run -e PORT=[redacted] --env=API_URL=[redacted] -e DEBUG=${DEBUG} nginx"
        );
    }

    #[test]
    fn password_flags_and_secret_suffixes() {
        assert_eq!(r("redis-server --requirepass s3cret --port 6379"), "redis-server --requirepass [redacted] --port 6379");
        assert_eq!(r("redis-cli -a s3cret ping"), "redis-cli -a [redacted] ping");
        assert_eq!(r("mysqladmin ping -pS3cret"), "mysqladmin ping -p[redacted]");
        assert_eq!(r("mysql -u root -pSecret shop"), "mysql -u root -p[redacted] shop");
        assert_eq!(r("SMTP_PASS: hunter2"), "SMTP_PASS: [redacted]");
        assert_eq!(r("MAIL_PASS=hunter2 DB_PWD=x SIGNING_KEY = 'abc'"), "MAIL_PASS=[redacted] DB_PWD=[redacted] SIGNING_KEY = '[redacted]'");
        assert_eq!(r("ENV DB_PASS hunter2\r\nENV PORT 80"), "ENV DB_PASS [redacted]\r\nENV PORT 80");
        assert_eq!(r("app --password=hunter2 --auth-token t0k"), "app --password=[redacted] --auth-token [redacted]");
        assert_eq!(r(r#"redis-server --requirepass "two words" --port 1"#), r#"redis-server --requirepass "[redacted]" --port 1"#);
        assert_eq!(r(r#"    test: ["CMD", "redis-cli", "-a", "s3cret", "ping"]"#), r#"    test: ["CMD", "redis-cli", "-a", "[redacted]", "ping"]"#);
        // Ordinary text stays.
        assert_eq!(r("docker run -p 8080:80 -p8443:443 --keep-alive nginx"), "docker run -p 8080:80 -p8443:443 --keep-alive nginx");
        assert_eq!(r("ls -a /data; gcc -pthread x.c"), "ls -a /data; gcc -pthread x.c");
        assert_eq!(r("cache key: users:42, bypass: true, passed: 3"), "cache key: users:42, bypass: true, passed: 3");
        assert_eq!(r("DB_PASS: ${DB_PASS}"), "DB_PASS: ${DB_PASS}");
        assert_eq!(redact_with_home("redis-cli -a s3cret\nmysql -pX1", None).count, 2);
    }

    #[test]
    fn counts_what_it_hides() {
        assert_eq!(redact_with_home("password=a token=b plain=c", None), Redacted { text: "password=[redacted] token=[redacted] plain=c".into(), count: 2 });
        assert_eq!(redact_with_home("nothing to see", None).count, 0);
        // Already-masked values aren't masked (or counted) twice.
        assert_eq!(redact_with_home("access_token=[redacted] 401", None), Redacted { text: "access_token=[redacted] 401".into(), count: 0 });
    }

    #[test]
    fn home_folders_become_a_tilde() {
        let out = redact_with_home(r"open C:\Users\Dana\src\shop\compose.yaml and c:\users\dana\x; C:\Users\Danae\y", Some(r"C:\Users\Dana"));
        assert_eq!(out.text, r"open ~\src\shop\compose.yaml and ~\x; C:\Users\Danae\y");
    }

    #[test]
    fn compose_environment_values_are_masked_but_keys_and_layout_stay() {
        let yaml = "services:\r\n  web:\r\n    image: shop/web\r\n    environment:\r\n      - PORT=8080\r\n      - \"API_URL=http://api:5000\"\r\n      - DEBUG=${DEBUG}\r\n      # a comment\r\n      - EMPTY=\r\n    ports:\r\n      - \"8080:80\"\r\n  api:\r\n    environment:\r\n      DB_HOST: db\r\n      DB_PASSWORD: \"hunter2\"\r\n      FROM_HOST:\r\n      <<: *defaults\r\n    command: [\"node\", \"server.js\"]\r\n  one:\r\n    environment: [A=1, B=${B}]\r\n  two:\r\n    environment: {A: 1, B: two}\r\n";
        let out = redact_compose(yaml);
        let expected = "services:\r\n  web:\r\n    image: shop/web\r\n    environment:\r\n      - PORT=[redacted]\r\n      - \"API_URL=[redacted]\"\r\n      - DEBUG=${DEBUG}\r\n      # a comment\r\n      - EMPTY=\r\n    ports:\r\n      - \"8080:80\"\r\n  api:\r\n    environment:\r\n      DB_HOST: [redacted]\r\n      DB_PASSWORD: \"[redacted]\"\r\n      FROM_HOST:\r\n      <<: *defaults\r\n    command: [\"node\", \"server.js\"]\r\n  one:\r\n    environment: [A=[redacted], B=${B}]\r\n  two:\r\n    environment: {A: [redacted], B: [redacted]}\r\n";
        assert_eq!(out.text, expected);
        assert_eq!(out.count, 7);
    }

    #[test]
    fn build_args_keep_ordinary_values_but_not_secrets() {
        let out = redact_compose("services:\n  web:\n    build:\n      args:\n        NODE_VERSION: \"22\"\n        NPM_TOKEN: abc123\n").text;
        assert!(out.contains("NODE_VERSION: \"22\"") && out.contains("NPM_TOKEN: [redacted]"), "{out}");
    }
}
