//! Finds a command line tool where the user's terminal finds it. Ported from HackDesk's
//! `executable-locator.ts` and `terminal-path.ts`.
//!
//! An app started from the Finder or a dock has a short `PATH` that misses Homebrew and npm. So the
//! user's login shell is asked for its `PATH`, and the places installers use are added.

use crate::process::run_login_shell;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const MARKER: &str = "__HACKDESK_LOGIN_PATH__";

/// They make a tool believe it runs inside another agent.
const NOT_PASSED_ON: [&str; 2] = ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT"];

pub(crate) type Env = Vec<(OsString, OsString)>;

fn var<'a>(env: &'a Env, name: &str) -> Option<&'a OsStr> {
    env.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_os_str())
}

/// The `PATH` the user has in a terminal. `printenv` reads it in any shell.
pub(crate) fn login_path(env: &Env) -> Option<String> {
    let usual = if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" };
    let shell = var(env, "SHELL").filter(|shell| Path::new(shell).is_absolute());
    let script = format!("echo {MARKER}; printenv PATH; echo {MARKER}");
    parse_login_path(&run_login_shell(shell.unwrap_or(OsStr::new(usual)), env, &script)?)
}

/// What is between the markers: a shell's startup files may print text of their own.
fn parse_login_path(output: &str) -> Option<String> {
    let mut parts = output.split(MARKER);
    let path = parts.nth(1)?.trim();
    parts.next()?;
    (!path.is_empty()).then(|| path.to_owned())
}

/// The folders to look for a tool in.
pub(crate) fn search_path(login: Option<&str>, env: &Env) -> Vec<PathBuf> {
    let home = var(env, "HOME").map(PathBuf::from).unwrap_or_default();
    let mine = var(env, "PATH").unwrap_or_default();
    let known = ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from).into_iter();
    let in_home = [
        ".local/bin",
        ".claude/local",
        ".opencode/bin",
        ".npm-global/bin",
        ".bun/bin",
        ".volta/bin",
        ".cargo/bin",
    ];
    let mut seen = HashSet::new();
    std::env::split_paths(login.unwrap_or_default())
        .chain(std::env::split_paths(mine))
        .chain(known)
        .chain(in_home.map(|folder| home.join(folder)))
        .chain(["/usr/bin", "/bin"].map(PathBuf::from))
        .filter(|folder| !folder.as_os_str().is_empty() && seen.insert(folder.clone()))
        .collect()
}

fn is_program(path: &Path) -> bool {
    path.metadata().is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

/// The program `command` names, or the one at `custom`, a path the user set.
pub(crate) fn find(command: &str, custom: Option<&str>, folders: &[PathBuf]) -> Result<PathBuf, String> {
    if let Some(custom) = custom.map(str::trim).filter(|path| !path.is_empty()) {
        let path = PathBuf::from(custom);
        let found = path.is_absolute() && is_program(&path);
        return if found { Ok(path) } else { Err(format!("No executable was found at {custom}.")) };
    }
    folders
        .iter()
        .map(|folder| folder.join(command))
        .find(|path| is_program(path))
        .ok_or_else(|| format!("The {command} command was not found on this computer."))
}

/// The variables to run `program` with. A tool from npm is a script that looks for `node` in `PATH`,
/// so the folders go along.
pub(crate) fn environment(program: &Path, folders: &[PathBuf], env: &Env) -> Env {
    let mut seen = HashSet::new();
    let folders = program.parent().into_iter().chain(folders.iter().map(PathBuf::as_path));
    let path = std::env::join_paths(folders.filter(|folder| seen.insert(*folder))).unwrap_or_default();
    let kept = env.iter().filter(|(key, _)| key != "PATH" && !NOT_PASSED_ON.iter().any(|name| key == name));
    kept.cloned().chain([("PATH".into(), path)]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn program(folder: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(folder).unwrap();
        let path = folder.join(name);
        fs::write(&path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    // "finds a command a Finder-launched app would miss and prepares its PATH"
    #[test]
    fn a_tool_is_found_where_the_login_shell_finds_it() {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("tools");
        let tool = program(&bin, "claude");
        let env: Env = [("HOME", home.path().as_os_str()), ("PATH", OsStr::new("/usr/bin"))]
            .into_iter()
            .chain([("CLAUDECODE", OsStr::new("1")), ("LANG", OsStr::new("C"))])
            .map(|(key, value)| (key.into(), value.into()))
            .collect();
        let folders = search_path(bin.to_str(), &env);
        assert_eq!(find("claude", None, &folders).as_ref(), Ok(&tool));
        let env = environment(&tool, &folders, &env);
        assert!(var(&env, "PATH").unwrap().to_str().unwrap().starts_with(bin.to_str().unwrap()));
        assert_eq!((var(&env, "CLAUDECODE"), var(&env, "LANG")), (None, Some(OsStr::new("C"))));
    }

    // "reports a missing command and rejects a custom path that is not an executable"
    #[test]
    fn what_is_missing_is_named() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("notes.txt");
        fs::write(&file, "").unwrap();
        assert_eq!(
            find("codex", None, &[home.path().into()]).unwrap_err(),
            "The codex command was not found on this computer."
        );
        let path = file.to_str().unwrap();
        assert_eq!(
            find("codex", Some(path), &[]).unwrap_err(),
            format!("No executable was found at {path}.")
        );
        assert!(find("codex", Some("bin/codex"), &[]).is_err(), "a relative path");
        let tool = program(home.path(), "my-codex");
        assert_eq!(find("codex", tool.to_str(), &[]), Ok(tool));
    }

    #[test]
    fn the_shells_path_is_read_from_among_what_its_startup_prints() {
        let output = format!("Welcome!\n{MARKER}\n/opt/bin:/bin\n{MARKER}\nbye\n");
        assert_eq!(parse_login_path(&output).as_deref(), Some("/opt/bin:/bin"));
        assert_eq!(parse_login_path("command not found"), None);

        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join(".bash_profile"), "echo hi; export PATH=/from/profile:$PATH\n").unwrap();
        let env: Env = [("HOME", home.path().as_os_str()), ("SHELL", OsStr::new("/bin/bash"))]
            .into_iter()
            .chain([("PATH", OsStr::new("/usr/bin:/bin"))])
            .map(|(key, value)| (key.into(), value.into()))
            .collect();
        assert!(login_path(&env).unwrap().starts_with("/from/profile:"));
    }
}
