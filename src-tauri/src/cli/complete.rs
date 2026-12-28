//! Shell completion. `quayside completions <shell>` prints a short script for bash, zsh, fish or
//! PowerShell; each asks `quayside __complete` for what fits where the cursor is, so the commands'
//! own descriptions drive it. Names that live in Quayside (containers, sandboxes) come from the
//! running app, and only when it's already running: pressing Tab never starts it.

use std::time::Duration;

use serde_json::{Value, json};

use super::{Arg, Command, Complete, Ctx, Kind, args::GLOBAL, names::engine_id, top};
use crate::engine::model::EngineKind;

pub const SHELLS: &[&str] = &["bash", "zsh", "fish", "powershell"];

/// How long a Tab waits for the app's names. Tests wait longer, since the stand-in app answers on a
/// machine that may be busy with other builds.
const APP_WAIT: Duration = if cfg!(test) { Duration::from_secs(10) } else { Duration::from_millis(800) };

/// The script that sets up completion in `shell`.
pub fn script(shell: &str) -> Option<&'static str> {
    Some(match shell {
        "bash" => {
            r#"# quayside completion for bash. Load it from ~/.bashrc with: eval "$(quayside completions bash)"
_quayside() {
    local IFS=$'\n'
    COMPREPLY=($(quayside __complete bash --at $((COMP_CWORD - 1)) -- "${COMP_WORDS[@]:1:COMP_CWORD}" 2>/dev/null))
}
complete -o default -F _quayside quayside
"#
        }
        "zsh" => {
            r#"#compdef quayside
# quayside completion for zsh. Load it from ~/.zshrc, after compinit, with: eval "$(quayside completions zsh)"
_quayside() {
    local -a items
    items=("${(@f)$(quayside __complete zsh --at $((CURRENT - 2)) -- "${(@)words[2,CURRENT]}" 2>/dev/null)}")
    if [[ -n "${items[1]}" ]]; then
        _describe -t quayside quayside items
    else
        _files
    fi
}
compdef _quayside quayside
"#
        }
        "fish" => {
            r#"# quayside completion for fish. Save it with: quayside completions fish > ~/.config/fish/completions/quayside.fish
function __quayside_complete
    set -l words (commandline -opc)[2..-1]
    set -l at (count $words)
    set -l items (quayside __complete fish --at $at -- $words (commandline -ct) 2>/dev/null)
    if test (count $items) -eq 0
        __fish_complete_path (commandline -ct)
    else
        printf '%s\n' $items
    end
end
complete -c quayside -f -a '(__quayside_complete)'
"#
        }
        "powershell" => {
            r#"# quayside completion for PowerShell. Load it from $PROFILE with: quayside completions powershell | Out-String | Invoke-Expression
Register-ArgumentCompleter -Native -CommandName quayside, quayside.cmd -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)
    $words = @($commandAst.CommandElements | Where-Object { $_.Extent.StartOffset -lt $cursorPosition } | Select-Object -Skip 1 | ForEach-Object { $_.ToString() })
    $at = if ($wordToComplete -eq '') { $words.Count } else { $words.Count - 1 }
    foreach ($item in @(quayside __complete powershell --at $at -- @words 2>$null)) {
        $value, $description = $item -split "`t", 2
        if (-not $description) { $description = $value }
        [System.Management.Automation.CompletionResult]::new($value, $value, 'ParameterValue', $description)
    }
}
"#
        }
        _ => return None,
    })
}

/// What can go where the cursor is: `words` is the command line after `quayside`, and `at` the
/// index of the word being completed (`words.len()` when it's a new, empty one).
pub fn candidates(ctx: &mut Ctx, words: &[String], at: usize) -> Vec<(String, String)> {
    let at = at.min(words.len());
    let current = words.get(at).map(String::as_str).unwrap_or_default();
    let before = &words[..at];
    let mut command: Option<&'static Command> = None;
    let mut placed = 0;
    let mut wants_value: Option<&'static Arg> = None;
    let mut options_done = false;
    for word in before {
        if wants_value.take().is_some() {
            continue;
        }
        let Some(c) = command else {
            if !word.starts_with('-') {
                match top().into_iter().find(|c| c.name == word && !c.hidden) {
                    Some(found) => command = Some(found),
                    None => return Vec::new(),
                }
            }
            continue;
        };
        if word == "--" {
            options_done = true;
        } else if !options_done && word.starts_with('-') {
            wants_value = option(c, word);
        } else if placed == 0
            && let Some(sub) = c.subcommands.iter().find(|s| s.name == word)
        {
            command = Some(sub);
        } else {
            placed += 1;
        }
    }
    let mut out: Vec<(String, String)> = match (command, wants_value) {
        (_, Some(arg)) => values(ctx, arg),
        (None, _) if current.starts_with('-') => options(GLOBAL.iter()),
        (None, _) => top()
            .into_iter()
            .filter(|c| !c.hidden)
            .map(|c| (c.name.to_string(), c.summary.to_string()))
            .chain([("help".into(), "Show help for a command".into())])
            .collect(),
        (Some(c), _) if current.starts_with('-') && !options_done => options(c.args.iter().chain(GLOBAL)),
        (Some(c), _) if !c.subcommands.is_empty() && placed == 0 => {
            c.subcommands.iter().filter(|s| !s.hidden).map(|s| (s.name.to_string(), s.summary.to_string())).collect()
        }
        (Some(c), _) => match c.args.iter().filter(|a| matches!(a.kind, Kind::Positional { .. })).nth(placed) {
            Some(arg) => values(ctx, arg),
            None => Vec::new(),
        },
    };
    let lower = current.to_ascii_lowercase();
    out.retain(|(value, _)| value.to_ascii_lowercase().starts_with(&lower));
    out
}

/// The option `word` names, when it takes a value that comes next.
fn option(command: &Command, word: &str) -> Option<&'static Arg> {
    let all = command.args.iter().chain(GLOBAL);
    let found = if let Some(long) = word.strip_prefix("--") {
        if long.contains('=') {
            return None;
        }
        all.into_iter().find(|a| a.is_option() && a.name == long)
    } else {
        let last = word.chars().last()?;
        all.into_iter().find(|a| a.short == Some(last) && word.len() == 2)
    };
    found.filter(|a| matches!(a.kind, Kind::Value(_)))
}

fn options<'a>(args: impl Iterator<Item = &'a Arg>) -> Vec<(String, String)> {
    args.filter(|a| a.is_option()).map(|a| (format!("--{}", a.name), a.help.to_string())).collect()
}

fn values(ctx: &mut Ctx, arg: &Arg) -> Vec<(String, String)> {
    match arg.complete {
        Complete::Choices(choices) | Complete::Suggest(choices) => choices.iter().map(|c| (c.to_string(), String::new())).collect(),
        Complete::Engines => EngineKind::HERE.iter().map(|k| (engine_id(*k).to_string(), k.display_name().to_string())).collect(),
        Complete::App(method) => match ctx.ask(method, json!({}), APP_WAIT) {
            Ok(Some(Value::Array(items))) => items.iter().filter_map(item).collect(),
            _ => Vec::new(),
        },
        Complete::Files | Complete::Nothing => Vec::new(),
    }
}

/// A name the app gave: `"web"`, `["web", "nginx:1.27"]` or `{ "name": "web", "description": … }`.
fn item(value: &Value) -> Option<(String, String)> {
    match value {
        Value::String(name) => Some((name.clone(), String::new())),
        Value::Array(pair) => Some((pair.first()?.as_str()?.to_string(), pair.get(1).and_then(Value::as_str).unwrap_or_default().to_string())),
        Value::Object(map) => Some((map.get("name")?.as_str()?.to_string(), map.get("description").and_then(Value::as_str).unwrap_or_default().to_string())),
        _ => None,
    }
    .filter(|(name, _)| !name.is_empty() && !name.contains(['\n', '\t']))
}

/// The lines `quayside __complete` prints for `shell`.
pub fn render(shell: &str, items: &[(String, String)]) -> String {
    items
        .iter()
        .map(|(value, description)| match shell {
            "zsh" => format!("{}:{}", value.replace(':', "\\:"), description),
            "fish" | "powershell" if !description.is_empty() => format!("{value}\t{description}"),
            _ => value.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}
