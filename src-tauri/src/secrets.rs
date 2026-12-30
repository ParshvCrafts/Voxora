//! The user's API keys, in the credential store of the system: Windows Credential Manager or the macOS
//! keychain. Nothing here logs, and no command hands a key back to the window.
//!
//! Every call can wait for the user (macOS asks after an update), so never call it on the main thread.

/// `app`: the app's id, so a test copy has its own keys. `server`: see `cloud::key_name`.
fn target(app: &str, server: &str) -> String {
    format!("{app}/{server}")
}

pub fn read(app: &str, server: &str) -> Result<Option<String>, String> {
    let bytes = os::read(&target(app, server))?;
    bytes.map(|b| String::from_utf8(b).map_err(|_| "the saved key is damaged".into())).transpose()
}

pub fn write(app: &str, server: &str, key: &str) -> Result<(), String> {
    os::write(&target(app, server), key.as_bytes())
}

/// Deleting a key that is not there is fine.
pub fn delete(app: &str, server: &str) -> Result<(), String> {
    os::delete(&target(app, server))
}

#[cfg(windows)]
mod os {
    use windows::Win32::Foundation::ERROR_NOT_FOUND;
    use windows::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
    };
    use windows::core::{HSTRING, PWSTR};

    fn missing(e: &windows::core::Error) -> bool {
        e.code() == ERROR_NOT_FOUND.to_hresult()
    }

    pub fn read(target: &str) -> Result<Option<Vec<u8>>, String> {
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        match unsafe { CredReadW(&HSTRING::from(target), CRED_TYPE_GENERIC, None, &mut found) } {
            Ok(()) => {}
            Err(e) if missing(&e) => return Ok(None),
            Err(e) => return Err(e.message()),
        }
        // SAFETY: on success `found` points to a credential that is ours until CredFree.
        unsafe {
            let c = &*found;
            let blob = if c.CredentialBlob.is_null() {
                Vec::new()
            } else {
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec()
            };
            CredFree(found.cast());
            Ok(Some(blob))
        }
    }

    pub fn write(target: &str, key: &[u8]) -> Result<(), String> {
        let (mut target, mut user) = (wide(target), wide("API key"));
        let mut blob = key.to_vec();
        let c = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlob: blob.as_mut_ptr(),
            CredentialBlobSize: blob.len() as u32,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        unsafe { CredWriteW(&c, 0) }.map_err(|e| e.message())
    }

    pub fn delete(target: &str) -> Result<(), String> {
        match unsafe { CredDeleteW(&HSTRING::from(target), CRED_TYPE_GENERIC, None) } {
            Err(e) if !missing(&e) => Err(e.message()),
            _ => Ok(()),
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
}

#[cfg(target_os = "macos")]
mod os {
    use security_framework::base::Error;
    use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

    const ACCOUNT: &str = "API key";
    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

    fn found<T>(r: Result<T, Error>) -> Result<Option<T>, String> {
        match r {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn read(target: &str) -> Result<Option<Vec<u8>>, String> {
        found(get_generic_password(target, ACCOUNT))
    }

    pub fn write(target: &str, key: &[u8]) -> Result<(), String> {
        set_generic_password(target, ACCOUNT, key).map_err(|e| e.to_string())
    }

    pub fn delete(target: &str) -> Result<(), String> {
        found(delete_generic_password(target, ACCOUNT)).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real store, under a name nothing else uses.
    #[test]
    fn a_key_is_kept_replaced_and_removed() {
        let app = format!("dev.voxora.test-{}", std::process::id());
        let (a, b) = ("https://a.example", "https://b.example");
        assert_eq!(read(&app, a), Ok(None));
        write(&app, a, "first").unwrap();
        write(&app, a, "second").unwrap();
        assert_eq!(read(&app, a), Ok(Some("second".into())));
        assert_eq!(read(&app, b), Ok(None), "a key belongs to one server");
        delete(&app, a).unwrap();
        delete(&app, a).unwrap();
        assert_eq!(read(&app, a), Ok(None));
    }
}
