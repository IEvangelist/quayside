//! `quayside __complete`, which the completion scripts call on every Tab: what fits where the
//! cursor is, one per line, in the form the shell reads.

use crate::cli::{Arg, Command, Complete, Ctx, Failure, Parsed, complete, exit};

pub const COMMAND: Command = Command {
    name: "__complete",
    summary: "Completions for the shell scripts",
    args: &[
        Arg::positional("shell", "bash, zsh, fish or powershell").complete(Complete::Choices(complete::SHELLS)),
        Arg::value("at", None, "<n>", "Which of the words is being completed, counting from 0"),
        Arg::rest_optional("words", "The command line after quayside"),
    ],
    run: Some(run),
    hidden: true,
    ..Command::EMPTY
};

fn run(ctx: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    let words = parsed.rest();
    // The scripts say which word the cursor is in; without --at it's the last one.
    let at = parsed.number("at", words.len().saturating_sub(1) as u64, 10_000)? as usize;
    let items = complete::candidates(ctx, words, at);
    let text = complete::render(parsed.required("shell"), &items);
    if !text.is_empty() {
        ctx.out.say(text);
    }
    Ok(exit::OK)
}
