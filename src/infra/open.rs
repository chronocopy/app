//! Opening the config file for the user: in an editor, or in Finder.

use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Result, bail};

use crate::domain::failure::{Code, Failure};

/// Tried in this order when nothing is set; `vi` is on every Mac.
const FALLBACKS: [&str; 3] = ["nano", "mcedit", "vi"];

/// The editor command: the flag, then `$VISUAL`, then `$EDITOR`, then the first fallback found in `path_dirs`.
fn choose_editor(
    flag: Option<&str>,
    visual: Option<&str>,
    editor: Option<&str>,
    path_dirs: &[PathBuf],
) -> Option<String> {
    let found = |name: &&&str| {
        path_dirs.iter().any(|dir| {
            fs::metadata(dir.join(name)).is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
    };
    [flag, visual, editor]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|command| !command.is_empty())
        .map(String::from)
        .or_else(|| FALLBACKS.iter().find(found).map(|name| (*name).to_string()))
}

/// Runs the editor on `path` and waits for it. The command may have arguments, and runs without a shell.
/// Returns the command that was used.
pub fn edit(path: &Path, flag: Option<&str>) -> Result<String> {
    let dirs: Vec<PathBuf> = env::var_os("PATH").map(|paths| env::split_paths(&paths).collect()).unwrap_or_default();
    let (visual, editor) = (env::var("VISUAL").ok(), env::var("EDITOR").ok());
    let hint = "Pass --editor, or set $EDITOR.";
    let Some(command) = choose_editor(flag, visual.as_deref(), editor.as_deref(), &dirs) else {
        bail!(Failure::new(Code::Config, "no editor found", hint))
    };
    let words: Vec<&str> = command.split_whitespace().collect();
    let [program, arguments @ ..] = words.as_slice() else {
        bail!(Failure::new(Code::Config, "no editor found", hint))
    };
    let status = Command::new(program)
        .args(arguments)
        .arg(path)
        .status()
        .map_err(|error| Failure::new(Code::Config, format!("cannot run {program}: {error}"), hint))?;
    if !status.success() {
        bail!(Failure::new(Code::Error, format!("{program} ended with {status}"), "The config file may be unchanged."));
    }
    Ok(command)
}

/// Selects `path` in Finder.
pub fn reveal(path: &Path) -> Result<()> {
    if !cfg!(target_os = "macos") {
        bail!(Failure::new(Code::Config, "config reveal needs macOS", "Use `chronocopy config path`."));
    }
    let status = Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .status()
        .map_err(|error| Failure::new(Code::Error, format!("cannot run open: {error}"), ""))?;
    if !status.success() {
        bail!(Failure::new(Code::Error, format!("open ended with {status}"), ""));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_with(names: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            let file = dir.path().join(name);
            fs::write(&file, "").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        dir
    }

    #[test]
    fn the_flag_beats_visual_beats_editor_beats_the_fallbacks() {
        let dir = dir_with(&["nano"]);
        let dirs = [dir.path().to_path_buf()];
        let pick = |flag, visual, editor| choose_editor(flag, visual, editor, &dirs).unwrap();
        assert_eq!(pick(Some("a"), Some("b"), Some("c")), "a");
        assert_eq!(pick(None, Some("b"), Some("c")), "b");
        assert_eq!(pick(None, None, Some("c -w")), "c -w");
        assert_eq!(pick(None, None, None), "nano");
    }

    #[test]
    fn empty_settings_are_ignored_and_fallbacks_keep_their_order() {
        let dir = dir_with(&["vi", "mcedit"]);
        let dirs = [dir.path().to_path_buf()];
        assert_eq!(choose_editor(Some(" "), Some(""), None, &dirs).unwrap(), "mcedit");
        assert_eq!(choose_editor(None, None, None, &[]), None);
    }

    #[test]
    fn a_file_that_cannot_run_is_not_an_editor() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("nano"), "").unwrap();
        assert_eq!(choose_editor(None, None, None, &[dir.path().to_path_buf()]), None);
    }
}
