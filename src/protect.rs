use std::ptr;

use anyhow::{Context, Result, ensure};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zeroize::{Zeroize, Zeroizing};

/**
 * Encrypt bytes for the signed-in Windows user.
 */
pub fn encrypt(plain: &[u8]) -> Result<Vec<u8>> {
    convert(plain, true).map(|data| data.to_vec()).context("Windows could not encrypt the settings")
}

/**
 * Decrypt bytes made by `encrypt`. They are wiped from memory when dropped.
 */
pub fn decrypt(data: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    convert(data, false).context("Windows could not decrypt the settings")
}

/**
 * Call Windows to encrypt or decrypt.
 *
 * The `unsafe` parts are sound because the input is only read, and the buffer that Windows
 * returns is copied, wiped and freed once.
 */
fn convert(input: &[u8], encrypt: bool) -> Result<Zeroizing<Vec<u8>>> {
    let source = CRYPT_INTEGER_BLOB { cbData: input.len().try_into()?, pbData: input.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: ptr::null_mut() };
    let (none, flags) = (ptr::null(), CRYPTPROTECT_UI_FORBIDDEN);
    let done = unsafe {
        if encrypt {
            CryptProtectData(&source, ptr::null(), none, ptr::null(), ptr::null(), flags, &mut output)
        } else {
            CryptUnprotectData(&source, ptr::null_mut(), none, ptr::null(), ptr::null(), flags, &mut output)
        }
    };
    ensure!(done != 0 && !output.pbData.is_null(), std::io::Error::last_os_error());
    unsafe {
        let buffer = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let result = Zeroizing::new(buffer.to_vec());
        buffer.zeroize();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * Encrypted data does not show the text and decrypts to the same bytes.
     */
    #[test]
    fn data_comes_back_and_is_hidden() {
        let data = encrypt(b"NewPw#4").unwrap();
        assert!(!data.windows(7).any(|part| part == b"NewPw#4"));
        assert_eq!(decrypt(&data).unwrap().as_slice(), b"NewPw#4");
        assert!(decrypt(b"NewPw#4").is_err());
    }
}
