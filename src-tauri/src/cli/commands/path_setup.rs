//! `quayside __path add|remove`, which the Windows installer's hooks run: after installing, it puts
//! the install folder's `bin` on the user's PATH (unless they took it off in Settings), and before
//! uninstalling it takes exactly that entry out (src-tauri/windows/hooks.nsh).

use crate::cli::{Arg, Command, Complete, Ctx, Failure, Parsed, exit, onpath};

pub const COMMAND: Command = Command {
    name: "__path",
    summary: "Put quayside on the PATH, or take it off, for the installer",
    args: &[Arg::positional("action", "add or remove").complete(Complete::Choices(&["add", "remove"]))],
    run: Some(run),
    hidden: true,
    ..Command::EMPTY
};

fn run(_: &mut Ctx, parsed: &Parsed) -> Result<i32, Failure> {
    onpath::installer(parsed.required("action") == "add", crate::home::dir().as_deref())?;
    Ok(exit::OK)
}
