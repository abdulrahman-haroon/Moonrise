use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::System::Threading::CREATE_NEW_CONSOLE;

use crate::win::{Outcome, fail};

fn find(program: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(format!("{program}.exe")))
        .find(|path| path.is_file())
}

pub fn hand_off(prompt: &str, folder: Option<&str>) -> Outcome<String> {
    let folder = folder
        .map(Path::new)
        .filter(|f| f.is_dir())
        .ok_or("Choose a coding folder in Settings first")?;
    let program = find("claude").ok_or("I could not find the coding agent on this PC")?;
    Command::new(program)
        .args(["--", prompt])
        .current_dir(folder)
        .creation_flags(CREATE_NEW_CONSOLE.0)
        .spawn()
        .map_err(fail)?;
    Ok(format!("Opened the coding agent in {}", folder.display()))
}
