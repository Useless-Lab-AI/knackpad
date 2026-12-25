//! API keys, kept in the Windows Credential Manager rather than in config.toml.

use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::core::{HSTRING, PWSTR};

fn target(provider: &str) -> HSTRING {
    HSTRING::from(format!("Knackpad/llm/{provider}"))
}

/// The stored key of an LLM provider, if any.
pub fn get(provider: &str) -> Option<String> {
    unsafe {
        let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
        CredReadW(&target(provider), CRED_TYPE_GENERIC, None, &mut credential).ok()?;
        let blob = std::slice::from_raw_parts(
            (*credential).CredentialBlob,
            (*credential).CredentialBlobSize as usize,
        );
        let key = String::from_utf8(blob.to_vec()).ok();
        CredFree(credential as *const _);
        key
    }
}

/// Store a provider's key; an empty key removes it.
pub fn set(provider: &str, key: &str) -> Result<(), String> {
    let target = target(provider);
    unsafe {
        if key.is_empty() {
            // Nothing stored is as good as deleted.
            let _ = CredDeleteW(&target, CRED_TYPE_GENERIC, None);
            return Ok(());
        }
        let mut name: Vec<u16> = target.iter().copied().chain([0]).collect();
        let mut blob = key.as_bytes().to_vec();
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        CredWriteW(&credential, 0).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_round_trips_and_can_be_removed() {
        let provider = format!("unit-test-{}", std::process::id());
        assert_eq!(get(&provider), None);
        set(&provider, "sk-测试-123").unwrap();
        assert_eq!(get(&provider).as_deref(), Some("sk-测试-123"));
        set(&provider, "").unwrap();
        assert_eq!(get(&provider), None);
    }
}
