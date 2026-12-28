//! `quayside completions <shell>`: a script that completes quayside's commands, options and the
//! names of containers and sandboxes as you type them. Each shell's line to load it is in the
//! script's first line and on the command-line docs page.

use serde_json::json;

use crate::cli::{Arg, Command, Complete, Ctx, Failure, Parsed, complete, exit};

pub const COMMAND: Command = Command {
    name: "completions",
    summary: "Print a script that completes quayside commands in bash, zsh, fish or PowerShell",
    order: 90,
    args: &[Arg::positional("shell", "bash, zsh, fish or powershell").complete(Complete::Choices(complete::SHELLS))],
    run: Some(run),
    examples: &[
        ("eval \"$(quayside completions bash)\"", "In ~/.bashrc: complete in bash"),
        ("quayside completions powershell | Out-String | Invoke-Expression", "In your PowerShell $PROFILE"),
    ],
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let shell = parsed.required("shell");
    let script = complete::script(shell).ok_or_else(|| Failure::usage(format!("Quayside has no completion script for {shell}.")))?;
    if ctx.json {
        ctx.out.json(&json!({ "shell": shell, "script": script }));
    } else {
        ctx.out.say(script);
    }
    Ok(exit::OK)
}
