//! Web pages the player gets to see in their own browser.

/// Opens a web page in the default browser. Explorer, used for the fixed ones,
/// doesn't take every address with a query.
pub fn open_page(url: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};
    if !url.starts_with("https://") && !url.starts_with("http://127.0.0.1:") {
        return Err("not a web page".into());
    }
    let h = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
    // Above 32 means it worked.
    if h.0 as isize > 32 { Ok(()) } else { Err(format!("Windows error {}", h.0 as isize)) }
}
