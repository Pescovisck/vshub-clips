//! A place for one secret in Windows' Credential Manager, which encrypts it
//! for the signed-in Windows user.

use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW};
use windows::core::{HSTRING, PWSTR};

pub struct WindowsVault {
    name: HSTRING,
}

impl WindowsVault {
    /// `name` is what Credential Manager lists it as.
    pub fn new(name: &str) -> Self {
        WindowsVault { name: name.into() }
    }
}

impl crate::youtube::Vault for WindowsVault {
    fn load(&self) -> Option<String> {
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            CredReadW(&self.name, CRED_TYPE_GENERIC, None, &mut found).ok()?;
            let c = &*found;
            let secret = (!c.CredentialBlob.is_null()).then(|| std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec());
            CredFree(found as *const _);
            String::from_utf8(secret?).ok().filter(|s| !s.is_empty())
        }
    }

    fn save(&self, token: &str) -> Result<(), String> {
        let (mut name, mut secret) = (self.name.to_vec(), token.as_bytes().to_vec());
        name.push(0);
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            CredentialBlobSize: secret.len() as u32,
            CredentialBlob: secret.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        unsafe { CredWriteW(&c, 0) }.map_err(|e| e.message())
    }

    fn clear(&self) -> Result<(), String> {
        match unsafe { CredDeleteW(&self.name, CRED_TYPE_GENERIC, None) } {
            Err(e) if e.code() != ERROR_NOT_FOUND.to_hresult() => Err(e.message()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::youtube::Vault;

    #[test]
    fn keeps_replaces_and_forgets() {
        let v = WindowsVault::new(&format!("VSHUB Clips test {}", std::process::id()));
        assert_eq!(v.load(), None);
        assert!(v.clear().is_ok());
        v.save("1//first").unwrap();
        v.save("1//second").unwrap();
        assert_eq!(v.load().as_deref(), Some("1//second"));
        v.clear().unwrap();
        assert_eq!(v.load(), None);
    }
}
