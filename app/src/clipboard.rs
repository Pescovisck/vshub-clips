//! Putting a file on the clipboard, the way Explorer's Copy does: pasting it
//! in a chat attaches it, and pasting it in a folder copies it there.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::core::w;

/// Windows' number for a list of files (CF_HDROP).
const FILES: u32 = 15;
/// Paste makes a copy, and leaves the file where it is.
const COPY: u32 = 1;

/// `window` is the app's own window, if it's there.
pub fn put_file(file: &Path, window: Option<isize>) -> Result<()> {
    let list = file_list(&std::path::absolute(file)?);
    unsafe {
        let owner = window.map(|w| HWND(w as *mut _));
        // Other programs hold it for a moment now and then.
        let mut tries = 0;
        while let Err(e) = OpenClipboard(owner) {
            tries += 1;
            if tries == 20 {
                return Err(e).context("another program is using the clipboard");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let res = EmptyClipboard().map_err(anyhow::Error::from).and_then(|()| {
            put(FILES, &list)?;
            put(RegisterClipboardFormatW(w!("Preferred DropEffect")), &COPY.to_le_bytes())
        });
        let _ = CloseClipboard();
        res
    }
}

unsafe fn put(format: u32, bytes: &[u8]) -> Result<()> {
    unsafe {
        let mem: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let p = GlobalLock(mem) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(mem));
            anyhow::bail!("no memory for the clipboard");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(mem);
        // From here on it's the clipboard's, unless it wasn't taken.
        if let Err(e) = SetClipboardData(format, Some(HANDLE(mem.0))) {
            let _ = GlobalFree(Some(mem));
            return Err(e.into());
        }
    }
    Ok(())
}

/// Windows' DROPFILES: where the names start, a point and a flag that aren't
/// used, and that the names are UTF-16. Then the names, and an empty one.
fn file_list(file: &Path) -> Vec<u8> {
    let head = [20u32, 0, 0, 0, 1];
    let name = file.as_os_str().encode_wide().chain([0, 0]);
    head.iter().flat_map(|v| v.to_le_bytes()).chain(name.flat_map(|c| c.to_le_bytes())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Doesn't touch the clipboard: whoever runs the tests may be using it.
    #[test]
    fn a_file_list_is_what_windows_expects() {
        let b = file_list(Path::new(r"D:\Vídeos\a.mp4"));
        assert_eq!(b.len(), 20 + (15 + 2) * 2);
        assert_eq!((b[0], b[16]), (20, 1));
        let name: Vec<u16> = b[20..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&name).unwrap(), "D:\\Vídeos\\a.mp4\0\0");
    }
}
