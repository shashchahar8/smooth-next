//! Secure per-user secret storage using Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`).
//! Encrypted blobs are bound to the signed-in Windows user account (protects at rest against
//! other users and offline theft, not same-user processes) and never stored as plaintext.
use std::path::Path;
use windows::core::{Error, Result, HSTRING};
use windows::Win32::Foundation::{LocalFree, E_FAIL, HLOCAL};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

fn zeroize(buf: &mut [u8]) {
    for b in buf {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

unsafe fn take_and_free(output: &mut CRYPT_INTEGER_BLOB, clear_before_free: bool) -> Vec<u8> {
    if output.pbData.is_null() {
        return Vec::new();
    }
    let slice = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
    let out = slice.to_vec();
    if clear_before_free {
        zeroize(slice);
    }
    let _ = LocalFree(Some(HLOCAL(output.pbData as _)));
    output.pbData = std::ptr::null_mut();
    output.cbData = 0;
    out
}

/// Encrypt `plain` with DPAPI (no UI prompts, user scope).
pub fn protect(plain: &[u8], label: &str) -> Result<Vec<u8>> {
    let mut input = CRYPT_INTEGER_BLOB { cbData: plain.len().min(u32::MAX as usize) as u32, pbData: plain.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let desc = HSTRING::from(label);
    unsafe {
        CryptProtectData(&mut input, &desc, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
        Ok(take_and_free(&mut output, false))
    }
}

/// Decrypt a blob previously produced by `protect`, zeroizing the native buffer before freeing.
pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>> {
    let mut input = CRYPT_INTEGER_BLOB { cbData: cipher.len().min(u32::MAX as usize) as u32, pbData: cipher.as_ptr() as *mut u8 };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&mut input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)?;
        Ok(take_and_free(&mut output, true))
    }
}

/// Atomically persist a secret string encrypted with DPAPI.
pub fn save_secret(path: &Path, label: &str, secret: &str) -> Result<()> {
    let blob = protect(secret.as_bytes(), label)?;
    smooth_core::store::write_atomic(path, &blob).map_err(|e| match e.raw_os_error() {
        Some(code) => Error::from_hresult(windows::core::HRESULT::from_win32(code as u32)),
        None => Error::from_hresult(E_FAIL),
    })
}

/// Load and decrypt a secret string previously saved by `save_secret`.
pub fn load_secret(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let mut plain = unprotect(&bytes).ok()?;
    match String::from_utf8(std::mem::take(&mut plain)) {
        Ok(s) => Some(s),
        Err(e) => {
            let mut b = e.into_bytes();
            zeroize(&mut b);
            None
        }
    }
}

/// Remove a stored secret file if it exists.
pub fn clear_secret(path: &Path) {
    let _ = std::fs::remove_file(path);
}
