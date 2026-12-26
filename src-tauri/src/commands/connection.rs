use super::error::{CmdError, CmdResult};
use crate::ldap::{MAX_PAGE_SIZE, MIN_PAGE_SIZE, SessionPool};
use crate::models::{ConnectionProfile, ServerInfo};
use crate::storage::AppStorage;
use tauri::State;

/// Keyring/fallback-vault key for a profile's bind password.
pub(crate) fn secret_key(profile_id: &str) -> String {
    format!("conn:{profile_id}")
}

fn clean_optional(value: &mut Option<String>) {
    let cleaned = value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    *value = cleaned;
}

fn normalize_and_validate(profile: &mut ConnectionProfile) -> CmdResult<()> {
    profile.name = profile.name.trim().to_string();
    profile.host = profile.host.trim().to_string();
    clean_optional(&mut profile.bind_dn);
    clean_optional(&mut profile.base_dn);
    clean_optional(&mut profile.custom_ca_pem);
    if profile.name.is_empty() {
        return Err(CmdError::new("invalidInput", "Connection name is required"));
    }
    if profile.host.is_empty() || profile.host.chars().any(char::is_whitespace) {
        return Err(CmdError::new(
            "invalidInput",
            "Host is required and must not contain spaces",
        ));
    }
    if profile.port == 0 {
        return Err(CmdError::new(
            "invalidInput",
            "Port must be between 1 and 65535",
        ));
    }
    if !(MIN_PAGE_SIZE..=MAX_PAGE_SIZE).contains(&profile.page_size) {
        return Err(CmdError::new(
            "invalidInput",
            format!("Page size must be between {MIN_PAGE_SIZE} and {MAX_PAGE_SIZE}"),
        ));
    }
    Ok(())
}

fn load_password(storage: &AppStorage, profile_id: &str) -> CmdResult<Option<String>> {
    storage.get_secret(&secret_key(profile_id)).map_err(|e| {
        CmdError::new(
            "storage",
            format!("The stored password could not be read ({e}). Re-enter it in the connection settings."),
        )
    })
}

#[tauri::command]
pub async fn list_profiles(storage: State<'_, AppStorage>) -> CmdResult<Vec<ConnectionProfile>> {
    Ok(storage.list_profiles()?)
}

/// `password`: `None` keeps the stored password, `Some("")` clears it, `Some(pw)` stores it.
#[tauri::command]
pub async fn save_profile(
    storage: State<'_, AppStorage>,
    mut profile: ConnectionProfile,
    password: Option<String>,
) -> CmdResult<ConnectionProfile> {
    if profile.id.trim().is_empty() {
        profile.id = uuid::Uuid::new_v4().to_string();
    }
    normalize_and_validate(&mut profile)?;
    storage.upsert_profile(&profile)?;
    match password.as_deref() {
        Some("") => storage.delete_secret(&secret_key(&profile.id))?,
        Some(pw) => storage.save_secret(&secret_key(&profile.id), pw)?,
        None => {}
    }
    Ok(profile)
}

#[tauri::command]
pub async fn delete_profile(
    storage: State<'_, AppStorage>,
    pool: State<'_, SessionPool>,
    profile_id: String,
) -> CmdResult<()> {
    pool.disconnect(&profile_id).await;
    storage.delete_profile(&profile_id)?;
    Ok(())
}

/// Connects with an unsaved profile, reports RootDSE info, and disconnects immediately.
#[tauri::command]
pub async fn test_connection(
    storage: State<'_, AppStorage>,
    mut profile: ConnectionProfile,
    password: Option<String>,
) -> CmdResult<ServerInfo> {
    normalize_and_validate(&mut profile)?;
    let password = match password.filter(|p| !p.is_empty()) {
        Some(pw) => Some(pw),
        None if !profile.id.trim().is_empty() => load_password(&storage, &profile.id)?,
        None => None,
    };
    if profile.id.trim().is_empty() {
        profile.id = format!("test-{}", uuid::Uuid::new_v4());
    }
    let pool = SessionPool::new();
    let id = profile.id.clone();
    let result = pool.connect(profile, password).await;
    pool.disconnect(&id).await;
    Ok(result?)
}

#[tauri::command]
pub async fn connect(
    storage: State<'_, AppStorage>,
    pool: State<'_, SessionPool>,
    profile_id: String,
) -> CmdResult<ServerInfo> {
    let profile = storage
        .get_profile(&profile_id)?
        .ok_or_else(|| CmdError::new("invalidInput", "Unknown connection profile"))?;
    let password = load_password(&storage, &profile_id)?;
    Ok(pool.connect(profile, password).await?)
}

#[tauri::command]
pub async fn disconnect(pool: State<'_, SessionPool>, profile_id: String) -> CmdResult<()> {
    pool.disconnect(&profile_id).await;
    Ok(())
}

/// Persists the Read-Only Lock and applies it to the live session immediately (G3.6).
#[tauri::command]
pub async fn set_read_only(
    storage: State<'_, AppStorage>,
    pool: State<'_, SessionPool>,
    profile_id: String,
    read_only: bool,
) -> CmdResult<ConnectionProfile> {
    let mut profile = storage
        .get_profile(&profile_id)?
        .ok_or_else(|| CmdError::new("invalidInput", "Unknown connection profile"))?;
    profile.read_only = read_only;
    storage.upsert_profile(&profile)?;
    if pool.is_connected(&profile_id) {
        pool.set_read_only(&profile_id, read_only)?;
    }
    Ok(profile)
}
