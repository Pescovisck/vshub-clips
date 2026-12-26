//! App updates: the rules around Tauri's updater (which checks the latest
//! GitHub release's `latest.json`, verifies the installer's signature and
//! runs it). The player decides when; it never interrupts a game or a video
//! being saved.

use std::path::PathBuf;

use crate::engine::Status;

pub const REPO_URL: &str = "https://github.com/Pescovisck/vshub-clips";

/// Whether this build updates itself: only once `plugins.updater` in
/// tauri.conf.json has the public half of the signing key (see "Releases" in
/// the README).
pub fn enabled(updater: Option<&serde_json::Value>) -> bool {
    updater.and_then(|u| u["pubkey"].as_str()).is_some_and(|k| !k.trim().is_empty())
}

/// How often to look for a new version while the app runs, after a first
/// look shortly after launch.
pub const CHECK_EVERY_S: u64 = 6 * 60 * 60;
pub const FIRST_CHECK_AFTER_S: u64 = 20;

/// How long the engine gets to finish writing before the installer runs.
pub const STOP_WITHIN: std::time::Duration = std::time::Duration::from_secs(10);

/// Why an update can't be installed now, if it can't. Installing closes the
/// app, so it waits until THE FINALS is closed (the next match could start
/// recording at any moment) and no video is being saved.
pub fn blocked(game_open: bool, status: Option<&Status>, saving_video: bool) -> Option<&'static str> {
    if game_open || status.is_some_and(|s| s.game_running || s.recording || s.live.is_some()) {
        Some("Close THE FINALS first, so no match is cut off.")
    } else if saving_video {
        Some("A video is being saved. Wait until it's done.")
    } else {
        None
    }
}

/// A version string as releases use it ("0.3.0", "1.0.0-beta.2").
pub fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 32 && v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
}

/// The release page for a version (its notes), or None for anything that
/// isn't a plain version.
pub fn release_url(version: &str) -> Option<String> {
    let v = version.trim().trim_start_matches('v');
    valid_version(v).then(|| format!("{REPO_URL}/releases/tag/v{v}"))
}

/// Left by an update just before the installer runs, so the new version
/// opens its window even when the old one was started hidden in the tray.
pub fn marker_path() -> PathBuf {
    crate::settings::config_dir().join("updated")
}

/// True once after an update (and clears the marker).
pub fn take_marker() -> bool {
    std::fs::remove_file(marker_path()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_the_game_and_for_videos() {
        assert_eq!(blocked(false, None, false), None);
        assert!(blocked(true, None, false).unwrap().contains("THE FINALS"));
        assert!(blocked(true, None, true).unwrap().contains("THE FINALS"));
        assert!(blocked(false, None, true).unwrap().contains("video"));
    }

    #[test]
    fn on_only_with_a_signing_key() {
        assert!(!enabled(None));
        assert!(!enabled(Some(&serde_json::json!({ "endpoints": [] }))));
        assert!(!enabled(Some(&serde_json::json!({ "pubkey": "" }))));
        assert!(enabled(Some(&serde_json::json!({ "pubkey": "dW50cnVzdGVk" }))));
    }

    /// The updater in the app's own configuration only looks at our releases,
    /// and refuses an installer signed for another version.
    #[test]
    fn looks_only_at_our_releases() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let u = &conf["plugins"]["updater"];
        assert_eq!(u["endpoints"], serde_json::json!([format!("{REPO_URL}/releases/latest/download/latest.json")]));
        assert_eq!(u["requireSignedVersion"], true);
        assert_eq!(conf["version"], env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn release_links_only_for_versions() {
        assert_eq!(release_url("0.3.0").as_deref(), Some("https://github.com/Pescovisck/vshub-clips/releases/tag/v0.3.0"));
        assert_eq!(release_url("v1.0.0-beta.2").as_deref(), Some("https://github.com/Pescovisck/vshub-clips/releases/tag/v1.0.0-beta.2"));
        for bad in ["", "latest", "1.0/../x", "1.0 & calc", "0.3.0?x=1"] {
            assert_eq!(release_url(bad), None, "{bad}");
        }
    }
}
