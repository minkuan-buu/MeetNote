use keyring::Entry;

const KEYRING_SERVICE: &str = "com.meetnote.desktop";

fn entry_for(provider_id: &str) -> Result<Entry, String> {
    let account = format!("{}_api_key", provider_id.trim().to_lowercase());
    Entry::new(KEYRING_SERVICE, &account).map_err(|e| format!("Keyring init error: {e}"))
}

/// Internal-only helper: reads API key from Windows Credential Manager.
/// Never expose raw keys back to Frontend IPC!
pub fn read_api_key_internal(provider_id: &str) -> Result<Option<String>, String> {
    let entry = entry_for(provider_id)?;
    match entry.get_password() {
        Ok(secret) => Ok(Some(secret)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(format!("Failed to read key from Windows Credential Manager: {e}")),
    }
}

#[tauri::command]
pub fn save_api_key(provider_id: String, api_key: String) -> Result<(), String> {
    let entry = entry_for(&provider_id)?;
    entry
        .set_password(api_key.trim())
        .map_err(|e| format!("Failed to store key in Windows Credential Manager: {e}"))
}

#[tauri::command]
pub fn has_api_key(provider_id: String) -> Result<bool, String> {
    Ok(read_api_key_internal(&provider_id)?.is_some())
}

#[tauri::command]
pub fn delete_api_key(provider_id: String) -> Result<(), String> {
    let entry = entry_for(&provider_id)?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("Failed to delete key: {e}")),
    }
}
