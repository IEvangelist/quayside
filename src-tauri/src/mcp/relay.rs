//! `quayside mcp`: what an agent runs. It speaks MCP over its standard input and output and relays
//! every byte to the running app over the per-user pipe, where the server itself lives. It opens no
//! window and starts nothing else. When Quayside isn't listening, it answers every request with an
//! error that says what to do, rather than launching the app behind the user's back.

use std::{ffi::OsString, io::Write as _, time::Duration};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::pipe;

pub const NOT_LISTENING: &str = "Quayside isn't running, or its MCP server is off. Open Quayside and turn on the MCP server on its AI page, then restart this server in your agent.";

/// A JSON-RPC server error: the request was fine, the server just can't serve it right now.
const UNAVAILABLE: i64 = -32000;

/// `quayside mcp`, with anything after it ignored. The executable comes first.
pub fn requested<I: IntoIterator<Item = OsString>>(args: I) -> bool {
    args.into_iter().nth(1).is_some_and(|a| a == "mcp")
}

/// The sandbox named by `quayside mcp --sandbox <id>`, when the agent was handed one.
pub fn sandbox_arg<I: IntoIterator<Item = OsString>>(args: I) -> Option<String> {
    let args: Vec<OsString> = args.into_iter().skip(2).collect();
    args.windows(2).find(|w| w[0] == "--sandbox").and_then(|w| w[1].to_str()).map(str::to_string)
}

/// `quayside mcp --all-tools`: the agent lists every tool from the start, for agents that don't
/// fetch the list again when load_toolset adds to it.
pub fn all_tools_arg<I: IntoIterator<Item = OsString>>(args: I) -> bool {
    args.into_iter().skip(2).any(|a| a == "--all-tools")
}

/// `quayside mcp --gateway`: the agent also gets the MCP servers added to Quayside's gateway, each
/// a toolset of its own.
pub fn gateway_arg<I: IntoIterator<Item = OsString>>(args: I) -> bool {
    args.into_iter().skip(2).any(|a| a == "--gateway")
}

/// What a relay asks for before any MCP.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub all_tools: bool,
    pub gateway: bool,
}

/// The first line a relay sends for --all-tools or --gateway, before any MCP.
pub fn options_header(options: Options) -> String {
    format!("{}\n", json!({ "quaysideOptions": { "allTools": options.all_tools, "gateway": options.gateway } }))
}

/// The options a first line asks for, if it's an options header. Any other first line is the
/// agent's first MCP message.
pub fn read_options(line: &[u8]) -> Option<Options> {
    let value: Value = serde_json::from_slice(line).ok()?;
    let options = value.get("quaysideOptions")?;
    let flag = |name: &str| options.get(name).and_then(Value::as_bool);
    let parsed = Options { all_tools: flag("allTools").unwrap_or(false), gateway: flag("gateway").unwrap_or(false) };
    // A header that names neither option as a boolean isn't one.
    (flag("allTools").is_some() || flag("gateway").is_some()).then_some(parsed)
}

/// The first line a handed-off relay sends, before any MCP: which sandbox, and its key.
pub fn handoff_header(id: &str, key: &str) -> String {
    format!("{}\n", json!({ "quaysideSandbox": { "id": id, "key": key } }))
}

/// Reads a hand-off header. Any other first line is the agent's first MCP message.
pub fn read_handoff(line: &[u8]) -> Option<(String, String)> {
    let value: Value = serde_json::from_slice(line).ok()?;
    let h = value.get("quaysideSandbox")?;
    Some((h.get("id")?.as_str()?.to_string(), h.get("key")?.as_str()?.to_string()))
}

/// Runs the relay to completion and returns the process exit code.
pub fn run() -> i32 {
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => {
            say(&format!("Quayside couldn't start its MCP relay: {e}"));
            return 1;
        }
    };
    let options = Options { all_tools: all_tools_arg(std::env::args_os()), gateway: gateway_arg(std::env::args_os()) };
    let code = runtime.block_on(relay(sandbox_arg(std::env::args_os()), options));
    // A read of standard input may still be blocked; it ends with the process.
    runtime.shutdown_timeout(Duration::from_millis(100));
    code
}

/// Writes to standard error, which agents show in their MCP server log. Without one, nothing happens.
fn say(message: &str) {
    let _ = writeln!(std::io::stderr(), "{message}");
}

async fn relay(sandbox: Option<String>, options: Options) -> i32 {
    // A sandbox hand-off lists that sandbox's tools only, so --all-tools and --gateway don't apply to it.
    let header = match sandbox {
        None => (options.all_tools || options.gateway).then(|| options_header(options)),
        Some(id) => match std::env::var(crate::sandbox::KEY_ENV) {
            Ok(key) if !key.trim().is_empty() => Some(handoff_header(&id, key.trim())),
            _ => {
                let message = format!("{} isn't set. Copy this agent's configuration again from Hand to Agent on Quayside's Sandboxes page.", crate::sandbox::KEY_ENV);
                say(&message);
                return refuse_all(&message).await;
            }
        },
    };
    let stream = match pipe::connect().await {
        Ok(stream) => stream,
        Err(e) => {
            let message = if e.kind() == std::io::ErrorKind::PermissionDenied { format!("Quayside's MCP pipe isn't safe to use: {e}") } else { NOT_LISTENING.to_string() };
            say(&message);
            return refuse_all(&message).await;
        }
    };
    let (mut from_app, mut to_app) = tokio::io::split(stream);
    if let Some(header) = header
        && to_app.write_all(header.as_bytes()).await.is_err()
    {
        say(NOT_LISTENING);
        return refuse_all(NOT_LISTENING).await;
    }
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    tokio::select! {
        // The agent closed its end: it's done with the server.
        _ = tokio::io::copy(&mut stdin, &mut to_app) => 0,
        _ = tokio::io::copy(&mut from_app, &mut stdout) => {
            let _ = stdout.flush().await;
            say("Quayside closed the connection: it quit, or its MCP server was turned off.");
            1
        }
    }
}

/// The reply to one message while Quayside isn't listening: an error for requests, nothing for
/// notifications, responses or anything unreadable.
pub fn refusal(message_line: &str, message: &str) -> Option<String> {
    let value: Value = serde_json::from_str(message_line.trim()).ok()?;
    let id = value.get("id").filter(|id| !id.is_null())?;
    value.get("method")?;
    Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": UNAVAILABLE, "message": message } }).to_string())
}

/// Answers every request with `message` until the agent closes standard input.
async fn refuse_all(message: &str) -> i32 {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(reply) = refusal(&line, message)
            && (stdout.write_all(format!("{reply}\n").as_bytes()).await.is_err() || stdout.flush().await.is_err())
        {
            break;
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn only_the_mcp_subcommand_runs_the_relay() {
        assert!(requested(args(&[r"C:\Program Files\Quayside\quayside.exe", "mcp"])));
        assert!(requested(args(&["quayside", "mcp", "--verbose"])));
        assert!(!requested(args(&["quayside"])));
        assert!(!requested(args(&["quayside", "--minimized"])));
        assert!(!requested(args(&["quayside", "--minimized", "mcp"])), "only as the first argument");
        assert!(!requested(args(&["quayside", "MCP"])));
        assert!(!requested(args(&["mcp"])), "the executable itself isn't the subcommand");
    }

    #[test]
    fn requests_get_a_clear_error_while_quayside_is_away() {
        let reply = refusal(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#, NOT_LISTENING).unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["error"]["code"], UNAVAILABLE);
        assert!(reply["error"]["message"].as_str().unwrap().contains("turn on the MCP server"));
        assert_eq!(serde_json::from_str::<Value>(&refusal(r#"{"jsonrpc":"2.0","id":"a","method":"tools/list"}"#, "x").unwrap()).unwrap()["id"], "a");
        assert_eq!(refusal(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, "x"), None);
        assert_eq!(refusal(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#, "x"), None);
        assert_eq!(refusal("not json", "x"), None);
    }

    #[test]
    fn a_handed_off_relay_names_its_sandbox_first() {
        assert_eq!(sandbox_arg(args(&["quayside", "mcp", "--sandbox", "1a2b3c4d"])).as_deref(), Some("1a2b3c4d"));
        assert_eq!(sandbox_arg(args(&["quayside", "mcp"])), None);
        assert_eq!(sandbox_arg(args(&["quayside", "mcp", "--sandbox"])), None);
        assert_eq!(sandbox_arg(args(&["quayside", "--sandbox", "x", "mcp"])), None, "only after mcp");
        let header = handoff_header("1a2b3c4d", "k3y");
        assert!(header.ends_with('\n') && header.matches('\n').count() == 1, "one line");
        assert_eq!(read_handoff(header.trim_end().as_bytes()), Some(("1a2b3c4d".into(), "k3y".into())));
        assert_eq!(read_handoff(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#), None, "an ordinary agent starts with MCP");
        assert_eq!(read_handoff(br#"{"quaysideSandbox":{"id":1}}"#), None);
    }

    #[test]
    fn all_tools_is_asked_for_with_a_first_line() {
        assert!(all_tools_arg(args(&["quayside", "mcp", "--all-tools"])));
        assert!(!all_tools_arg(args(&["quayside", "mcp"])));
        assert!(!all_tools_arg(args(&["quayside", "--all-tools", "mcp"])), "only after mcp");
        let header = options_header(Options { all_tools: true, gateway: false });
        assert!(header.ends_with('\n') && header.matches('\n').count() == 1, "one line");
        assert_eq!(read_options(header.trim_end().as_bytes()), Some(Options { all_tools: true, gateway: false }));
        assert_eq!(read_handoff(header.trim_end().as_bytes()), None, "it opens no sandbox");
        assert_eq!(read_options(br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#), None);
        assert_eq!(read_options(br#"{"quaysideOptions":{"allTools":"yes"}}"#), None);
        assert_eq!(read_options(br#"{"quaysideOptions":{"allTools":true}}"#), Some(Options { all_tools: true, gateway: false }), "what earlier relays send");
    }

    #[test]
    fn the_gateway_is_asked_for_with_the_same_line() {
        assert!(gateway_arg(args(&["quayside", "mcp", "--gateway"])));
        assert!(!gateway_arg(args(&["quayside", "--gateway", "mcp"])), "only after mcp");
        let both = Options { all_tools: true, gateway: true };
        assert_eq!(read_options(options_header(both).trim_end().as_bytes()), Some(both));
        let gateway = Options { all_tools: false, gateway: true };
        assert_eq!(read_options(options_header(gateway).trim_end().as_bytes()), Some(gateway));
    }
}
