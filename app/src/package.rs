//! Running from the Microsoft Store package (see msix/). Windows runs a
//! packaged app a little differently: it keeps what the app writes under
//! AppData and in the registry in a private place, which other programs
//! (Explorer, Windows' own startup) don't see.

use std::path::{Path, PathBuf};

/// The startup task's name in msix/Package.appxmanifest.
const STARTUP_TASK: windows::core::PCWSTR = windows::core::w!("VshubClipsStartup");

/// Whether this process runs from the Store package.
pub fn installed() -> bool {
    use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INSTALLED.get_or_init(|| {
        let mut len = 0u32;
        unsafe { GetCurrentPackageFullName(&mut len, None) != APPMODEL_ERROR_NO_PACKAGE }
    })
}

/// Runs a call that waits for Windows on a thread of its own: waiting on the
/// window's thread could block the answer.
fn off_thread<T: Send + 'static>(f: impl FnOnce() -> windows::core::Result<T> + Send + 'static) -> anyhow::Result<T> {
    Ok(std::thread::spawn(f).join().map_err(|_| anyhow::anyhow!("the call to Windows failed"))??)
}

/// Start with Windows, from the package's startup task. Someone who turned it
/// off in Task Manager or Settings has to turn it on again there: Windows
/// doesn't let the app do it.
pub fn start_with_windows(enabled: bool) -> anyhow::Result<()> {
    use windows::ApplicationModel::{StartupTask, StartupTaskState};
    let state = off_thread(move || {
        let task = StartupTask::GetAsync(&unsafe { STARTUP_TASK.to_hstring() })?.join()?;
        match (enabled, task.State()?) {
            (true, StartupTaskState::Disabled) => task.RequestEnableAsync()?.join(),
            (false, StartupTaskState::Enabled) => {
                task.Disable()?;
                task.State()
            }
            (_, state) => Ok(state),
        }
    })?;
    let on = state == StartupTaskState::Enabled || state == StartupTaskState::EnabledByPolicy;
    log::info!("start with Windows: {}", if on { "on" } else { "off" });
    anyhow::ensure!(on == enabled, "Windows keeps it {} (Settings > Apps > Startup)", if on { "on" } else { "off" });
    Ok(())
}

/// Whether Windows started the app by itself, through the startup task.
pub fn started_by_windows() -> bool {
    use windows::ApplicationModel::Activation::ActivationKind;
    use windows::ApplicationModel::AppInstance;
    installed() && AppInstance::GetActivatedEventArgs().and_then(|a| a.Kind()).is_ok_and(|k| k == ActivationKind::StartupTask)
}

/// Asks to record without the yellow border Windows draws around a captured
/// window. A packaged app has to; Windows may show a prompt the first time.
pub fn ask_for_borderless_capture() {
    use windows::Graphics::Capture::{GraphicsCaptureAccess, GraphicsCaptureAccessKind};
    std::thread::spawn(|| match GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless).and_then(|a| a.join()) {
        Ok(status) => log::info!("recording without a border: access {}", status.0),
        Err(e) => log::warn!("recording without a border: {e}"),
    });
}

/// Where a file really is, for showing its folder in Explorer.
pub fn real_path(p: &Path) -> PathBuf {
    let Ok(real) = p.canonicalize() else { return p.to_path_buf() };
    match real.to_string_lossy().strip_prefix(r"\\?\") {
        Some(s) if !s.starts_with("UNC\\") => PathBuf::from(s),
        _ => p.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_dont_run_from_a_package() {
        assert!(!installed());
        assert!(!started_by_windows());
    }

    #[test]
    fn real_paths_open_in_explorer() {
        let f = std::env::temp_dir().join(format!("vshub-real-path-{}", std::process::id()));
        std::fs::write(&f, b"x").unwrap();
        let p = real_path(&f);
        assert!(p.exists() && !p.to_string_lossy().starts_with(r"\\?\"), "{}", p.display());
        std::fs::remove_file(&f).unwrap();
        assert_eq!(real_path(&f), f);
    }
}
