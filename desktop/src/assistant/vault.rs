//! Windows Credential Manager. The origin comes only from the reviewed
//! provider configuration. No credential ever enters an Alujo project.
use super::*;
pub(super) enum KeyAction<'a> {
    Read,
    Save(&'a str),
    Remove,
}

pub fn change_key(service: &Service, key: Option<&str>) -> Result<()> {
    credential(service, key.map_or(KeyAction::Remove, KeyAction::Save)).map(drop)
}

#[cfg(windows)]
pub(super) fn credential(service: &Service, action: KeyAction<'_>) -> Result<String> {
    use windows_sys::Win32::Security::Credentials::*;
    if service.provider == Provider::Local {
        return Err(fail("Local mode does not use a credential."));
    }
    let mut target: Vec<u16> = format!("Alujo/assistant/{}\0", service.origin()?)
        .encode_utf16()
        .collect();
    let error = || {
        fail("Credential unavailable. Save a key for this provider in Windows Credential Manager.")
    };
    match action {
        KeyAction::Save(key) => {
            provider::validate_key(key)?;
            let mut bytes = key.as_bytes().to_vec();
            let mut user: Vec<u16> = "Alujo\0".encode_utf16().collect();
            let entry = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: target.as_mut_ptr(),
                UserName: user.as_mut_ptr(),
                CredentialBlobSize: bytes.len() as u32,
                CredentialBlob: bytes.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            // SAFETY: buffers are live for the call, terminated for wide strings,
            // and CredentialBlobSize is the exact length of the validated bytes.
            let ok = unsafe { CredWriteW(&entry, 0) };
            bytes.fill(0);
            if ok == 0 {
                return Err(error());
            }
        }
        KeyAction::Remove => {
            // SAFETY: target is a terminated UTF-16 buffer.
            if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
                return Err(error());
            }
        }
        KeyAction::Read => {
            let mut ptr = std::ptr::null_mut();
            // SAFETY: target is terminated and the out pointer lives through
            // the call. Read only the returned byte count before CredFree.
            unsafe {
                if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 || ptr.is_null()
                {
                    return Err(error());
                }
                let len = (*ptr).CredentialBlobSize as usize;
                let blob = (*ptr).CredentialBlob;
                let bytes = if blob.is_null() || len > 2400 {
                    vec![]
                } else {
                    std::slice::from_raw_parts(blob, len).to_vec()
                };
                CredFree(ptr.cast());
                let value = String::from_utf8(bytes).map_err(|_| error())?;
                provider::validate_key(&value)?;
                return Ok(value);
            }
        }
    }
    Ok(String::new())
}

#[cfg(not(windows))]
pub(super) fn credential(_service: &Service, action: KeyAction<'_>) -> Result<String> {
    if let KeyAction::Save(key) = action {
        provider::validate_key(key)?;
    }
    Err(fail(
        "Cloud credentials require Windows Credential Manager in this preview. Local mode is available.",
    ))
}
