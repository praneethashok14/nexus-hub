//! API keys live only in the Secret Service (KDE Wallet on Plasma, or any other
//! org.freedesktop.secrets provider), or the login Keychain on macOS. There is
//! deliberately no file fallback.

const SERVICE: &str = "nexus";
const STORE: &str = if cfg!(target_os = "macos") { "the macOS Keychain" } else { "KDE Wallet / Secret Service" };

fn entry(provider: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &format!("api-key:{provider}")).map_err(describe)
}

fn describe(e: keyring::Error) -> String {
    match e {
        keyring::Error::NoDefaultStore | keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) if cfg!(target_os = "macos") => {
            format!("Couldn't reach {STORE} ({e}). Allow NEXUS when macOS asks for Keychain access, then try again.")
        }
        keyring::Error::NoDefaultStore | keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) => {
            format!("Couldn't reach {STORE} ({e}). Make sure KDE Wallet is enabled in System Settings, then try again.")
        }
        other => other.to_string(),
    }
}

pub fn get(provider: &str) -> Result<Option<String>, String> {
    match entry(provider)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(describe(e)),
    }
}

pub fn set(provider: &str, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return delete(provider);
    }
    entry(provider)?.set_password(key).map_err(describe)
}

pub fn delete(provider: &str) -> Result<(), String> {
    match entry(provider)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(describe(e)),
    }
}

pub fn available() -> Result<(), String> {
    keyring::Entry::store_status()
        .as_ref()
        .map(|_| ())
        .map_err(|e| format!("{STORE} is not available: {e}"))
}
