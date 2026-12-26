//! Keys and passwords that the user gives to extensions. The system keeps them, not a file of Kanade.
//! Tests, and systems that Kanade does not know yet, only remember them until the end.

use std::collections::HashMap;
use std::sync::Mutex;

use kanade_core::{Result, fail};

use crate::lock;

/// The longest that is kept.
const MOST: usize = 2000;
static HERE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

fn name(extension: &str, id: &str) -> String {
    format!("Kanade/{extension}/{id}")
}
fn for_now() -> bool {
    !cfg!(windows) || std::env::var_os("KANADE_SILENT").is_some()
}

/// Keeps a secret. An empty one is forgotten.
pub fn keep(extension: &str, id: &str, secret: &str) -> Result<()> {
    if secret.len() > MOST { return fail("That is too long for a key") }
    let n = name(extension, id);
    if for_now() {
        let mut l = lock(&HERE);
        let l = l.get_or_insert_default();
        if secret.is_empty() { l.remove(&n); } else { l.insert(n, secret.into()); }
        return Ok(());
    }
    #[cfg(windows)]
    windows::keep(&n, secret)?;
    Ok(())
}

pub fn get(extension: &str, id: &str) -> Option<String> {
    let n = name(extension, id);
    if for_now() { return lock(&HERE).as_ref()?.get(&n).cloned() }
    #[cfg(windows)]
    return windows::get(&n);
    #[cfg(not(windows))]
    None
}

/// The Credential Manager, for this user on this computer.
#[cfg(windows)]
mod windows {
    use kanade_core::{Error, Result};
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    pub fn keep(name: &str, secret: &str) -> Result<()> {
        let (mut n, mut user) = (wide(name), wide("Kanade"));
        // SAFETY: every pointer is to something that lives until the end of the call, and the lengths are theirs.
        let done = unsafe {
            if secret.is_empty() { CredDeleteW(n.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 || GetLastError() == ERROR_NOT_FOUND } else {
                let c = CREDENTIALW { Type: CRED_TYPE_GENERIC, TargetName: n.as_mut_ptr(), CredentialBlobSize: secret.len() as u32, CredentialBlob: secret.as_ptr().cast_mut(), Persist: CRED_PERSIST_LOCAL_MACHINE, UserName: user.as_mut_ptr(), ..std::mem::zeroed() };
                CredWriteW(&c, 0) != 0
            }
        };
        if done { Ok(()) } else { Err(Error(format!("Windows does not keep the key: {}", std::io::Error::last_os_error()))) }
    }
    pub fn get(name: &str) -> Option<String> {
        let n = wide(name);
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: Windows gives a valid record or says no. It is copied before it is given back.
        unsafe {
            if CredReadW(n.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) == 0 || p.is_null() { return None }
            let c = &*p;
            let s = if c.CredentialBlob.is_null() { None } else { String::from_utf8(std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()).ok() };
            CredFree(p.cast());
            s
        }
    }
}
