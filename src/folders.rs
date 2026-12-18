//! Where agents are installed, and where they run.
//!
//! An application started from the Dock gets a `PATH` with the system folders only, while the agents
//! live in the user's home or in Homebrew. So those folders are searched too.

use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

/// Where the installers of the agents put them, under the home folder.
const IN_HOME: [&str; 6] = [
    ".local/bin",
    ".claude/local",
    ".grok/bin",
    ".bun/bin",
    ".volta/bin",
    ".npm-global/bin",
];

/// Where Homebrew and npm put programs for everybody.
const FOR_EVERYBODY: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// The folders of `PATH`, then the usual places that are not in it.
pub(crate) fn usual() -> Vec<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    with_usual(&path, env::home_dir())
}

fn with_usual(path: &OsStr, home: Option<PathBuf>) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = env::split_paths(path).collect();
    let in_home = home
        .into_iter()
        .flat_map(|home| IN_HOME.map(|folder| home.join(folder)));
    for folder in in_home.chain(FOR_EVERYBODY.map(PathBuf::from)) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// The first program of this name that may be executed.
pub(crate) fn find(program: &str, folders: &[PathBuf]) -> Option<PathBuf> {
    folders
        .iter()
        .map(|folder| folder.join(program))
        .find(|path| is_program(path))
}

fn is_program(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|file| !file.is_dir() && file.permissions().mode() & 0o111 != 0)
}

/// The `PATH` for an agent: a script needs its interpreter, and that lies in the same folders.
pub(crate) fn as_path(folders: &[PathBuf]) -> OsString {
    // A folder with a colon in its name cannot be in a PATH at all. The agent then gets ours.
    env::join_paths(folders)
        .unwrap_or_else(|_colon| env::var_os("PATH").unwrap_or_else(|| OsStr::new("").to_owned()))
}

/// An empty folder to run in. Agents read instructions and settings from the folder they start in and
/// from those above it, and none of that belongs in the answer.
pub(crate) fn empty() -> io::Result<PathBuf> {
    // One folder for all runs, because Cursor keeps a record of every folder it has seen.
    let folder = env::temp_dir().join("agentmux");
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_is_found() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        fs::create_dir_all(first.path().join("folder")).unwrap();
        fs::write(first.path().join("tool"), "no program").unwrap();
        let tool = second.path().join("tool");
        fs::write(&tool, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
        let folders = [first.path().to_owned(), second.path().to_owned()];

        assert_eq!(find("tool", &folders), Some(tool));
        assert_eq!(find("folder", &folders), None);
        assert_eq!(find("missing", &folders), None);
    }

    #[test]
    fn the_home_of_the_installers_is_searched_whatever_the_path_is() {
        let path = OsStr::new("/usr/bin:/home/me/.local/bin");

        let expected = [
            "/usr/bin",
            "/home/me/.local/bin",
            "/home/me/.claude/local",
            "/home/me/.grok/bin",
            "/home/me/.bun/bin",
            "/home/me/.volta/bin",
            "/home/me/.npm-global/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
        ];
        assert_eq!(
            with_usual(path, Some("/home/me".into())),
            expected.map(PathBuf::from)
        );
    }
}
