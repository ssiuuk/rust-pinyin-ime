//! Stores the Google refresh token. On Windows it is encrypted with DPAPI so only
//! the same Windows user can read it; elsewhere it is a file readable by the owner.

use std::io;
use std::path::Path;

#[cfg(windows)]
mod imp {
    use std::io;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    fn run(data: &[u8], protect: bool) -> io::Result<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        // SAFETY: valid input blob; the output blob is allocated by the system
        // and freed with LocalFree below.
        let ok = unsafe {
            if protect {
                CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            } else {
                CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            }
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the system returned cbData bytes at pbData.
        let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
        unsafe { LocalFree(out.pbData as _) };
        Ok(v)
    }

    pub fn protect(d: &[u8]) -> io::Result<Vec<u8>> {
        run(d, true)
    }
    pub fn unprotect(d: &[u8]) -> io::Result<Vec<u8>> {
        run(d, false)
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn protect(d: &[u8]) -> std::io::Result<Vec<u8>> {
        Ok(d.to_vec())
    }
    pub fn unprotect(d: &[u8]) -> std::io::Result<Vec<u8>> {
        Ok(d.to_vec())
    }
}

pub fn store(path: &Path, secret: &[u8]) -> io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, imp::protect(secret)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

pub fn load(path: &Path) -> io::Result<Vec<u8>> {
    imp::unprotect(&std::fs::read(path)?)
}
