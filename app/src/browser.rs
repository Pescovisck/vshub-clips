//! Web pages the player gets to see in their own browser, and pages of Windows' Settings.

/// Opens a web page in the default browser. Explorer, used for the fixed ones,
/// doesn't take every address with a query.
pub fn open_page(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://127.0.0.1:") {
        return Err("not a web page".into());
    }
    shell_open(url)
}

/// Opens one of the pages of Windows' Settings, or of its Store, that the app sends people to.
pub fn open_settings(page: &str) -> Result<(), String> {
    shell_open(match page {
        "microphone" => "ms-settings:privacy-microphone",
        "sound" => "ms-settings:sound",
        // Microsoft's free AV1 Video Extension, in the Store.
        "av1" => "ms-windows-store://pdp/?ProductId=9MVZQVXJBQ9V",
        "language" => "ms-settings:regionlanguage",
        _ => return Err("no such page".into()),
    })
}

fn shell_open(url: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};
    let h = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
    // Above 32 means it worked.
    if h.0 as isize > 32 { Ok(()) } else { Err(format!("Windows error {}", h.0 as isize)) }
}
