//! Saving a match card: the picture of a match the interface draws (card.js).

use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};

/// Where they go, in the recordings folder.
pub const FOLDER: &str = "cards";
/// What every PNG starts with.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Saves `png` under `name`, next to the ones that are there already.
pub fn save(root: &Path, name: &str, png: &[u8]) -> Result<PathBuf> {
    ensure!(png.starts_with(PNG), "that isn't a picture");
    let name = crate::export::file_safe(name);
    let dir = root.join(FOLDER);
    std::fs::create_dir_all(&dir)?;
    let path = crate::export::unique_path(&dir, &format!("{}.png", if name.is_empty() { "Match" } else { &name }));
    std::fs::write(&path, png)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_gets_a_file_of_its_own() {
        let root = std::env::temp_dir().join(format!("vshub-card-{}", std::process::id()));
        let saved = |name: &str| save(&root, name, PNG).unwrap().strip_prefix(root.join(FOLDER)).unwrap().to_string_lossy().into_owned();
        assert_eq!(saved("Won - Nozomi/Citadel"), "Won - Nozomi_Citadel.png");
        assert_eq!(saved("Won - Nozomi/Citadel"), "Won - Nozomi_Citadel (2).png");
        assert_eq!(saved(r"..\..\x"), ".._.._x.png");
        assert_eq!(saved(" "), "Match.png");
        assert!(save(&root, "x", b"MZ").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
