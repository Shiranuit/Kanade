//! Keys and passwords that the user gives to extensions. The system keeps them, not a file of Kanade.
//! Tests, and a Linux without a place for passwords, only remember them until the end.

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
    std::env::var_os("KANADE_SILENT").is_some()
}

/// Keeps a secret. An empty one is forgotten.
pub fn keep(extension: &str, id: &str, secret: &str) -> Result<()> {
    if secret.len() > MOST { return fail("That is too long for a key") }
    let n = name(extension, id);
    let kept = !for_now() && system::keep(&n, secret)?;
    let mut l = lock(&HERE);
    let l = l.get_or_insert_default();
    if secret.is_empty() || kept { l.remove(&n); } else { l.insert(n, secret.into()); }
    Ok(())
}

pub fn get(extension: &str, id: &str) -> Option<String> {
    let n = name(extension, id);
    let here = lock(&HERE).as_ref().and_then(|l| l.get(&n).cloned());
    if here.is_some() || for_now() { here } else { system::get(&n) }
}

/// Whether there is one, without the system asking the user to unlock anything.
pub fn has(extension: &str, id: &str) -> bool {
    let n = name(extension, id);
    lock(&HERE).as_ref().is_some_and(|l| l.contains_key(&n)) || !for_now() && system::has(&n)
}

/// The Credential Manager, for this user on this computer.
#[cfg(windows)]
mod system {
    use kanade_core::{Error, Result};
    use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
    use windows_sys::Win32::Security::Credentials::{CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    pub fn keep(name: &str, secret: &str) -> Result<bool> {
        let (mut n, mut user) = (wide(name), wide("Kanade"));
        // SAFETY: every pointer is to something that lives until the end of the call, and the lengths are theirs.
        let done = unsafe {
            if secret.is_empty() { CredDeleteW(n.as_ptr(), CRED_TYPE_GENERIC, 0) != 0 || GetLastError() == ERROR_NOT_FOUND } else {
                let c = CREDENTIALW { Type: CRED_TYPE_GENERIC, TargetName: n.as_mut_ptr(), CredentialBlobSize: secret.len() as u32, CredentialBlob: secret.as_ptr().cast_mut(), Persist: CRED_PERSIST_LOCAL_MACHINE, UserName: user.as_mut_ptr(), ..std::mem::zeroed() };
                CredWriteW(&c, 0) != 0
            }
        };
        if done { Ok(true) } else { Err(Error(format!("Windows does not keep the key: {}", std::io::Error::last_os_error()))) }
    }
    pub fn has(name: &str) -> bool {
        get(name).is_some()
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

/// The Keychain.
#[cfg(target_os = "macos")]
mod system {
    use kanade_core::{Error, Result};
    use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

    /// What macOS says when there is no such entry.
    const NONE: i32 = -25300;

    pub fn keep(name: &str, secret: &str) -> Result<bool> {
        let done = if secret.is_empty() { delete_generic_password("Kanade", name).or_else(|e| if e.code() == NONE { Ok(()) } else { Err(e) }) } else { set_generic_password("Kanade", name, secret.as_bytes()) };
        done.map(|()| true).map_err(|e| Error(format!("The Keychain does not keep the key: {e}")))
    }
    pub fn get(name: &str) -> Option<String> {
        String::from_utf8(get_generic_password("Kanade", name).ok()?).ok()
    }
    pub fn has(name: &str) -> bool {
        get(name).is_some()
    }
}

/// The desktop's place for passwords, such as GNOME Keyring or KWallet.
#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use std::collections::HashMap;

    use kanade_core::{Error, Result};
    use secret_service::{EncryptionType, Error as Trouble, blocking::SecretService};

    fn about(name: &str) -> HashMap<&str, &str> {
        [("application", "kanade"), ("key", name)].into()
    }
    /// False when this computer has no such place. Then the key is only remembered until the end.
    pub fn keep(name: &str, secret: &str) -> Result<bool> {
        let run = || {
            let s = SecretService::connect(EncryptionType::Dh)?;
            if secret.is_empty() {
                let found = s.search_items(about(name))?;
                for x in found.unlocked.iter().chain(&found.locked) { if x.is_locked()? { x.unlock()? } x.delete()? }
                return Ok(());
            }
            let c = s.get_any_collection()?;
            if c.is_locked()? { c.unlock()? }
            c.create_item(name, about(name), secret.as_bytes(), true, "text/plain").map(drop)
        };
        match run() {
            Ok(()) => Ok(true),
            Err(Trouble::Unavailable | Trouble::NoResult) => Ok(false),
            Err(e) => Err(Error(format!("The key could not be kept: {e}"))),
        }
    }
    pub fn get(name: &str) -> Option<String> {
        let s = SecretService::connect(EncryptionType::Dh).ok()?;
        let found = s.search_items(about(name)).ok()?;
        let x = found.unlocked.first().or(found.locked.first())?;
        if x.is_locked().ok()? { x.unlock().ok()? }
        String::from_utf8(x.get_secret().ok()?).ok()
    }
    pub fn has(name: &str) -> bool {
        SecretService::connect(EncryptionType::Dh).is_ok_and(|s| s.search_items(about(name)).is_ok_and(|f| !f.unlocked.is_empty() || !f.locked.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::system::*;

    /// Writes to the real place for passwords, so it only runs when asked for, as on GitHub's computers.
    #[test]
    #[ignore = "uses this computer's own passwords"]
    fn the_system_keeps_it() {
        let n = "Kanade/a-test/key";
        assert!(keep(n, "").unwrap(), "there is no place for passwords here");
        assert!(!has(n) && get(n).is_none());
        for secret in ["abc-123", "another \u{97f3}"] {
            assert!(keep(n, secret).unwrap());
            assert!(has(n));
            assert_eq!(get(n).as_deref(), Some(secret));
        }
        assert!(keep(n, "").unwrap());
        assert!(!has(n) && get(n).is_none());
    }
}
