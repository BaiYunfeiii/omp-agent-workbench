//! Opaque local image references. Only the owning Windows user and workspace
//! can decrypt them. The extension never gets a path to this store.
use std::{fs, io::Read, path::PathBuf};
pub const LIMIT: usize = 4;
pub const BYTES: usize = 4 * 1024 * 1024;
const MAX: usize = 16 * 1024 * 1024;
const WRITE: &str = "无法加密保存图片，请检查本机空间和权限。";
const INVALID: &str = "图片已失效，请移除后重新粘贴。";

fn key(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn path(instance: &str, id: &str) -> Result<PathBuf, &'static str> {
    if !key(instance) || !key(id) {
        return Err(INVALID);
    }
    let home = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(WRITE)?;
    Ok(home
        .join("OMP-Agent-Workbench")
        .join("images")
        .join(instance)
        .join(format!("{id}.bin")))
}

pub fn entropy(instance: &str, id: &str) -> String {
    format!("OMP-Agent-Workbench/images/1/{instance}/{id}")
}

pub fn load(instance: &str, id: &str) -> Result<Vec<u8>, &'static str> {
    let file = path(instance, id)?;
    if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= MAX as u64) {
        return Err(INVALID);
    }
    let mut buf = Vec::new();
    fs::File::open(file)
        .map_err(|_| INVALID)?
        .take(MAX as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| INVALID)?;
    let data = protect(&buf, false, &entropy(instance, id))?;
    if data.len() > BYTES || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(INVALID);
    }
    Ok(data)
}

#[cfg(windows)]
pub fn protect(input: &[u8], seal: bool, entropy: &str) -> Result<Vec<u8>, &'static str> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    if input.is_empty() || input.len() > MAX {
        return Err(if seal { WRITE } else { INVALID });
    }
    let blob = |b: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: b.len() as u32,
        pbData: b.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // Current Windows user only. No plaintext fallback and no interactive prompt.
    // DPAPI owns the returned buffer until we free it with LocalFree.
    unsafe {
        let data = blob(input);
        let salt = blob(entropy.as_bytes());
        let ok = if seal {
            CryptProtectData(
                &data,
                null(),
                &salt,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &data,
                null_mut(),
                &salt,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return Err(if seal { WRITE } else { INVALID });
        }
        let len = out.cbData as usize;
        let result = if len > 0 && len <= MAX {
            Ok(std::slice::from_raw_parts(out.pbData, len).to_vec())
        } else {
            Err(if seal { WRITE } else { INVALID })
        };
        LocalFree(out.pbData.cast());
        result
    }
}

#[cfg(not(windows))]
pub fn protect(_: &[u8], _: bool, _: &str) -> Result<Vec<u8>, &'static str> {
    Err(WRITE)
}
