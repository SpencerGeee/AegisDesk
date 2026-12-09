//! Windows Credential Manager vault. Secrets never touch SQLite, config files or logs.
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};
use zeroize::Zeroizing;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn target(provider: &str) -> Vec<u16> {
    crate::identity::cred_target(provider).encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn write(id: &str, secret: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!secret.is_empty(), "empty secret");
    let mut t = target(id);
    let mut user = wide("aegisdesk");
    let mut blob = Zeroizing::new(secret.as_bytes().to_vec());
    let cred = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(t.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: PWSTR(user.as_mut_ptr()),
        ..Default::default()
    };
    unsafe { CredWriteW(&cred, 0)? };
    Ok(())
}

pub fn read(id: &str) -> anyhow::Result<Option<Zeroizing<String>>> {
    // New prefix first; fall back to the pre-rename `AegisDesk:` target so existing
    // vault entries survive the identity rename (writes always use the new prefix).
    match read_target(&target(id))? {
        Some(s) => Ok(Some(s)),
        None => read_target(&wide(&format!("AegisDesk:{id}"))),
    }
}

fn read_target(t: &[u16]) -> anyhow::Result<Option<Zeroizing<String>>> {
    let mut p: *mut CREDENTIALW = std::ptr::null_mut();
    unsafe {
        if let Err(e) = CredReadW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, 0, &mut p) {
            if e.code() == ERROR_NOT_FOUND.to_hresult() {
                return Ok(None);
            }
            return Err(e.into());
        }
        let c = &*p;
        let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
        let s = Zeroizing::new(String::from_utf8_lossy(bytes).into_owned());
        CredFree(p as *const _);
        Ok(Some(s))
    }
}

pub fn delete(id: &str) -> anyhow::Result<()> {
    let t = target(id);
    match unsafe { CredDeleteW(PCWSTR(t.as_ptr()), CRED_TYPE_GENERIC, 0) } {
        Err(e) if e.code() != ERROR_NOT_FOUND.to_hresult() => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn credman_roundtrip() {
        let id = "unit-test-secret";
        super::write(id, "s3cr3t").unwrap();
        assert_eq!(super::read(id).unwrap().unwrap().as_str(), "s3cr3t");
        super::delete(id).unwrap();
        assert!(super::read(id).unwrap().is_none());
    }
}
