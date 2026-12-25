//! The logo in the tray and on the taskbar: white, or dark where Windows uses
//! its light theme and white would disappear. Drawn for each size it is shown
//! at, so it stays sharp.

/// The logo in both colours at one size: (pixels, white, dark), as PNG.
type Icon = (i32, &'static [u8], &'static [u8]);

macro_rules! icons {
    ($($px:literal),*) => {
        [$(($px, include_bytes!(concat!("../icons/small/white-", $px, ".png")), include_bytes!(concat!("../icons/small/dark-", $px, ".png")))),*]
    };
}
const ICONS: [Icon; 8] = icons!(16, 20, 24, 28, 32, 40, 48, 64);

/// The logo as a PNG, at least `px` wide if there is one that large.
pub fn png(px: i32, light: bool) -> &'static [u8] {
    let (_, white, dark) = ICONS.iter().find(|i| i.0 >= px).unwrap_or(&ICONS[ICONS.len() - 1]);
    if light { dark } else { white }
}

const THEME_KEY: windows::core::PCWSTR = windows::core::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

/// The taskbar and tray are light (Windows' own theme, not the one for apps).
pub fn light_taskbar() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let mut light = 0u32;
    let mut size = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, THEME_KEY, windows::core::w!("SystemUsesLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut light as *mut u32 as *mut _), Some(&mut size)) };
    r.is_ok() && light != 0
}

/// Calls `f` whenever the theme settings change, on its own thread.
pub fn on_theme_change(f: impl Fn() + Send + 'static) {
    use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, RegNotifyChangeKeyValue, RegOpenKeyExW};
    let _ = std::thread::Builder::new().name("theme".into()).spawn(move || unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, THEME_KEY, None, KEY_NOTIFY, &mut key).is_err() {
            return;
        }
        while RegNotifyChangeKeyValue(key, false, REG_NOTIFY_CHANGE_LAST_SET, None, false).is_ok() {
            f();
        }
    });
}

/// The width of a tray icon, and of a window's taskbar icon.
pub fn sizes() -> (i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXICON, SM_CXSMICON};
    unsafe { (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CXICON)) }
}

/// Puts the logo on a window: its small icon and the one the taskbar shows.
pub fn set_on_window(hwnd: *mut core::ffi::c_void, light: bool) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR, SendMessageW, WM_SETICON};
    let (small, big) = sizes();
    for (kind, px) in [(ICON_SMALL, small), (ICON_BIG, big)] {
        unsafe {
            // The window keeps using it: it isn't freed. A theme change is rare.
            match CreateIconFromResourceEx(png(px, light), true, 0x0003_0000, px, px, LR_DEFAULTCOLOR) {
                Ok(icon) => {
                    SendMessageW(HWND(hwnd), WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
                }
                Err(e) => log::warn!("window icon: {e}"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_size_shown() {
        // A PNG's width is at byte 16.
        let width = |b: &[u8]| i32::from_be_bytes(b[16..20].try_into().unwrap());
        for (want, got) in [(16, 16), (17, 20), (24, 24), (36, 40), (64, 64), (96, 64)] {
            assert_eq!((width(png(want, false)), width(png(want, true))), (got, got));
        }
        assert_ne!(png(16, false), png(16, true));
    }

    #[test]
    fn windows_can_draw_them() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateIconFromResourceEx, DestroyIcon, LR_DEFAULTCOLOR};
        for (px, white, dark) in ICONS {
            for b in [white, dark] {
                let icon = unsafe { CreateIconFromResourceEx(b, true, 0x0003_0000, px, px, LR_DEFAULTCOLOR) }.unwrap();
                let _ = unsafe { DestroyIcon(icon) };
            }
        }
    }
}
