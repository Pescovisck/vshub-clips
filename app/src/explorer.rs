//! Opening folders, and showing files in them, in Windows Explorer.
//!
//! Explorer opens Documents, without an error, whenever it can't make sense of
//! what it's given. It also reads its command line in its own way: the quotes
//! go around the path alone (`/select,"D:\The Finals\a.mp4"`), a bare comma
//! ends the path, and `/` isn't a separator. `Command::arg` quotes the whole
//! argument, and only when it has a space, so the line is written out here.

use std::ffi::{OsStr, OsString};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

/// Opens a folder, made first if it isn't there.
pub fn open_folder(folder: &Path) -> Result<()> {
    let folder = full(folder)?;
    std::fs::create_dir_all(&folder).with_context(|| format!("Couldn't open {}", folder.display()))?;
    run(&quoted("", &folder))
}

/// Opens the folder a file is in, with the file selected.
pub fn show_file(file: &Path) -> Result<()> {
    let file = full(file)?;
    if !file.exists() {
        bail!("That file isn't there anymore: {}", file.display());
    }
    run(&quoted("/select,", &file))
}

/// The whole path, written with backslashes.
fn full(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        bail!("That isn't a full folder path, like D:\\Videos.");
    }
    Ok(std::path::absolute(path)?)
}

fn quoted(before: &str, path: &Path) -> OsString {
    let mut line = OsString::from(before);
    for part in [OsStr::new("\""), path.as_os_str(), OsStr::new("\"")] {
        line.push(part);
    }
    line
}

fn run(line: &OsStr) -> Result<()> {
    Command::new("explorer").raw_arg(line).spawn().context("Couldn't start Explorer")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_path_is_quoted() {
        let clip = Path::new(r"D:\ARTHUR\Vídeos\The Finals\clips\Ace, twice - Seoul.mp4");
        assert_eq!(quoted("/select,", clip), OsStr::new(r#"/select,"D:\ARTHUR\Vídeos\The Finals\clips\Ace, twice - Seoul.mp4""#));
        assert_eq!(quoted("", Path::new(r"D:\a,b")), OsStr::new(r#""D:\a,b""#));
    }

    #[test]
    fn paths_get_backslashes() {
        assert_eq!(full(Path::new("D:/The Finals/clips")).unwrap(), Path::new(r"D:\The Finals\clips"));
        assert_eq!(full(Path::new("D:/The Finals/clips")).unwrap().as_os_str(), OsStr::new(r"D:\The Finals\clips"));
    }

    #[test]
    fn what_explorer_would_turn_into_documents_is_an_error() {
        assert!(open_folder(Path::new("")).is_err());
        assert!(open_folder(Path::new("clips")).is_err());
        assert!(show_file(&std::env::temp_dir().join("vshub no such clip.mp4")).is_err());
    }
}
