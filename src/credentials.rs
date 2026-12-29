use std::ptr;

use anyhow::{Result, bail};
use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
use windows_sys::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW};
use zeroize::Zeroizing;

use crate::secret::Secret;

/**
 * Where version 0.1.0 kept the admin, import and export passwords.
 */
pub const OLD_KEYS: [&str; 3] = ["admin", "import", "export"];

/**
 * The zero-ended entry name for `key`.
 */
fn target(key: &str) -> Vec<u16> {
    format!("OraFlow/{key}").encode_utf16().chain([0]).collect()
}

/**
 * Read a saved password, or `None` when there is none.
 *
 * The `unsafe` parts are sound because the name ends with a zero, and the entry that Windows
 * returns is copied before it is freed once.
 */
pub fn load(key: &str) -> Result<Option<Secret>> {
    let name = target(key);
    let mut entry: *mut CREDENTIALW = ptr::null_mut();
    if unsafe { CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut entry) } == 0 {
        return match unsafe { GetLastError() } {
            ERROR_NOT_FOUND => Ok(None),
            code => bail!("Windows could not read the saved password (error {code})."),
        };
    }
    let bytes = unsafe {
        let size = (*entry).CredentialBlobSize as usize;
        let copy =
            if size == 0 { Vec::new() } else { std::slice::from_raw_parts((*entry).CredentialBlob, size).to_vec() };
        CredFree(entry as *const _);
        Zeroizing::new(copy)
    };
    Ok(std::str::from_utf8(&bytes).ok().filter(|text| !text.is_empty()).map(Secret::new))
}

/**
 * Remove a saved password. Nothing happens when there is none.
 *
 * The `unsafe` call is sound because the name ends with a zero.
 */
pub fn delete(key: &str) {
    unsafe { CredDeleteW(target(key).as_ptr(), CRED_TYPE_GENERIC, 0) };
}

#[cfg(test)]
mod tests {
    use anyhow::ensure;
    use windows_sys::Win32::Security::Credentials::{CRED_PERSIST_LOCAL_MACHINE, CredWriteW};

    use super::*;

    /**
     * Save a password, replacing the one stored under `key`.
     *
     * The `unsafe` parts are sound because `CREDENTIALW` is plain data that may be all zero, and the
     * name and password buffers live until the call returns.
     */
    fn save(key: &str, password: &Secret) -> Result<()> {
        let mut name = target(key);
        let mut bytes = Zeroizing::new(password.expose().as_bytes().to_vec());
        ensure!(!bytes.is_empty(), "The password is empty.");
        let mut entry: CREDENTIALW = unsafe { std::mem::zeroed() };
        entry.Type = CRED_TYPE_GENERIC;
        entry.TargetName = name.as_mut_ptr();
        entry.CredentialBlobSize = bytes.len() as u32;
        entry.CredentialBlob = bytes.as_mut_ptr();
        entry.Persist = CRED_PERSIST_LOCAL_MACHINE;
        if unsafe { CredWriteW(&entry, 0) } == 0 {
            bail!("Windows could not save the password (error {}).", unsafe { GetLastError() });
        }
        Ok(())
    }

    /**
     * A password survives a round trip through the real store and leaves nothing behind.
     */
    #[test]
    fn password_is_saved_read_and_deleted() {
        let key = format!("test-{}", std::process::id());
        assert!(load(&key).unwrap().is_none());
        save(&key, &Secret::new("p@ss \u{995}")).unwrap();
        let read = load(&key).unwrap();
        delete(&key);
        assert_eq!(read.unwrap().expose(), "p@ss \u{995}");
        assert!(load(&key).unwrap().is_none());
    }
}
