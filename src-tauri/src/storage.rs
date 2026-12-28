use crate::models::{ConnectionProfile, SavedSearch, SearchScope, SecurityMode};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::{
    ChaCha20Poly1305, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use keyring::Entry;
use rand::RngCore;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use thiserror::Error;

const KEYRING_SERVICE: &str = "dev.dirlite.desktop";
const SCHEMA_VERSION: i64 = 2;
const PROFILE_COLUMNS: &str = "id, name, host, port, security, trust_self_signed, custom_ca_pem, bind_dn, base_dn, page_size, read_only";
const AUDIT_COLUMNS: &str = "id, timestamp_utc, connection_id, target_dn, operation, diff_ldif, undo_ldif IS NOT NULL, undone_at IS NOT NULL";

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("SQLite database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("Serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Encryption/decryption failed for fallback vault")]
    Crypto,
    #[error("Storage mutex poisoned")]
    LockPoisoned,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AuditLogEntry {
    pub id: i64,
    pub timestamp_utc: String,
    pub connection_id: String,
    pub target_dn: String,
    pub operation: String, // "MODIFY", "ADD", "DELETE", "MODDN", "LDIF_IMPORT", "UNDO"
    pub diff_ldif: String,
    pub undo_available: bool,
    pub undone: bool,
}

/// Input for `record_audit_full`. LDIF fields never contain secrets (G3.8).
pub struct NewAudit<'a> {
    pub connection_id: &'a str,
    pub target_dn: &'a str,
    pub operation: &'a str,
    pub diff_ldif: &'a str,
    pub before_ldif: Option<&'a str>,
    pub after_ldif: Option<&'a str>,
    pub undo_ldif: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct AuditDetail {
    pub entry: AuditLogEntry,
    pub before_ldif: Option<String>,
    pub after_ldif: Option<String>,
    pub undo_ldif: Option<String>,
}

fn zeroize_bytes(buf: &mut [u8]) {
    for b in buf {
        // SAFETY: `b` is a valid mutable reference to an initialized byte.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

pub struct AppStorage {
    conn: Mutex<Connection>,
    fallback_key: [u8; 32],
    legacy_fallback_key: [u8; 32],
    fallback_cipher: ChaCha20Poly1305,
    legacy_fallback_cipher: ChaCha20Poly1305,
    used_fallback_vault: AtomicBool,
}

impl Drop for AppStorage {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.fallback_key);
        zeroize_bytes(&mut self.legacy_fallback_key);
    }
}

impl AppStorage {
    /// Initializes SQLite in WAL mode at `db_path` (pass `Path::new(":memory:")` in unit tests).
    pub fn open(db_path: &Path) -> Result<Self, StorageError> {
        let conn = Connection::open(db_path)?;

        #[cfg(unix)]
        if db_path != Path::new(":memory:") && !db_path.as_os_str().is_empty() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(db_path, std::fs::Permissions::from_mode(0o600));
        }

        // `journal_mode` returns the resulting mode as a row, so it must be read back.
        let _mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;

        Self::run_migrations(&conn)?;

        let fallback_key = load_or_create_fallback_key(db_path);
        let legacy_fallback_key = derive_machine_fallback_key(db_path);
        let fallback_cipher = ChaCha20Poly1305::new(&fallback_key.into());
        let legacy_fallback_cipher = ChaCha20Poly1305::new(&legacy_fallback_key.into());

        Ok(Self {
            conn: Mutex::new(conn),
            fallback_key,
            legacy_fallback_key,
            fallback_cipher,
            legacy_fallback_cipher,
            used_fallback_vault: AtomicBool::new(false),
        })
    }

    pub fn used_fallback_vault(&self) -> bool {
        self.used_fallback_vault.load(Ordering::Relaxed)
    }

    fn db(&self) -> Result<MutexGuard<'_, Connection>, StorageError> {
        self.conn.lock().map_err(|_| StorageError::LockPoisoned)
    }

    fn run_migrations(conn: &Connection) -> Result<(), StorageError> {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS connection_profiles (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                security TEXT NOT NULL,
                trust_self_signed INTEGER NOT NULL DEFAULT 0,
                custom_ca_pem TEXT,
                bind_dn TEXT,
                base_dn TEXT,
                page_size INTEGER NOT NULL DEFAULT 500,
                read_only INTEGER NOT NULL DEFAULT 1,
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );

            -- Encrypted fallback vault used automatically when OS Keyring/D-Bus is unavailable
            CREATE TABLE IF NOT EXISTS fallback_secrets (
                secret_key TEXT PRIMARY KEY,
                nonce_b64 TEXT NOT NULL,
                ciphertext_b64 TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );

            -- Local audit trail for directory mutations & LDIF imports
            CREATE TABLE IF NOT EXISTS audit_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                timestamp_utc TEXT NOT NULL DEFAULT (datetime('now')),
                connection_id TEXT NOT NULL,
                target_dn TEXT NOT NULL,
                operation TEXT NOT NULL,
                diff_ldif TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_audit_conn_time
                ON audit_log(connection_id, timestamp_utc DESC);
            "#,
        )?;

        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < SCHEMA_VERSION {
            let tx = conn.unchecked_transaction()?;
            for (column, decl) in [
                ("before_ldif", "TEXT"),
                ("after_ldif", "TEXT"),
                ("undo_ldif", "TEXT"),
                ("undone_at", "TEXT"),
            ] {
                add_column_if_missing(&tx, "audit_log", column, decl)?;
            }
            tx.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS saved_searches (
                    id TEXT PRIMARY KEY,
                    connection_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    base_dn TEXT NOT NULL,
                    scope TEXT NOT NULL,
                    filter TEXT NOT NULL,
                    attributes_json TEXT NOT NULL DEFAULT '[]',
                    created_at TEXT NOT NULL DEFAULT (datetime('now'))
                );
                CREATE INDEX IF NOT EXISTS idx_saved_searches_conn
                    ON saved_searches(connection_id, name);
                "#,
            )?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.commit()?;
        }
        Ok(())
    }

    // ========================================================================
    // Connection Profile CRUD
    // ========================================================================

    pub fn upsert_profile(&self, profile: &ConnectionProfile) -> Result<(), StorageError> {
        let conn = self.db()?;
        conn.execute(
            r#"
            INSERT INTO connection_profiles (
                id, name, host, port, security, trust_self_signed,
                custom_ca_pem, bind_dn, base_dn, page_size, read_only, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, datetime('now'))
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                host = excluded.host,
                port = excluded.port,
                security = excluded.security,
                trust_self_signed = excluded.trust_self_signed,
                custom_ca_pem = excluded.custom_ca_pem,
                bind_dn = excluded.bind_dn,
                base_dn = excluded.base_dn,
                page_size = excluded.page_size,
                read_only = excluded.read_only,
                updated_at = datetime('now')
            "#,
            params![
                profile.id,
                profile.name,
                profile.host,
                profile.port,
                security_to_str(&profile.security),
                profile.trust_self_signed as i32,
                profile.custom_ca_pem,
                profile.bind_dn,
                profile.base_dn,
                profile.page_size,
                profile.read_only as i32,
            ],
        )?;
        Ok(())
    }

    pub fn list_profiles(&self) -> Result<Vec<ConnectionProfile>, StorageError> {
        let conn = self.db()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {PROFILE_COLUMNS} FROM connection_profiles ORDER BY name COLLATE NOCASE ASC"
        ))?;
        let rows = stmt.query_map([], profile_from_row)?;
        let mut profiles = Vec::new();
        for p in rows {
            profiles.push(p?);
        }
        Ok(profiles)
    }

    pub fn get_profile(&self, id: &str) -> Result<Option<ConnectionProfile>, StorageError> {
        let conn = self.db()?;
        let profile = conn
            .query_row(
                &format!("SELECT {PROFILE_COLUMNS} FROM connection_profiles WHERE id = ?1"),
                params![id],
                profile_from_row,
            )
            .optional()?;
        Ok(profile)
    }

    pub fn delete_profile(&self, id: &str) -> Result<(), StorageError> {
        {
            let conn = self.db()?;
            conn.execute("DELETE FROM connection_profiles WHERE id = ?1", params![id])?;
            conn.execute(
                "DELETE FROM saved_searches WHERE connection_id = ?1",
                params![id],
            )?;
        }
        let _ = self.delete_secret(&format!("conn:{}", id));
        Ok(())
    }

    // ========================================================================
    // Secret Storage: OS Keyring First -> ChaCha20Poly1305 SQLite Fallback (G3.7)
    // ========================================================================

    pub fn save_secret(&self, secret_key: &str, plaintext: &str) -> Result<(), StorageError> {
        // 1. Attempt native OS Keychain / Credential Manager / D-Bus Secret Service
        if let Ok(entry) = Entry::new(KEYRING_SERVICE, secret_key)
            && entry.set_password(plaintext).is_ok()
        {
            // Clean up any stale fallback entry if OS keyring succeeded
            let _ = self.delete_fallback_secret(secret_key);
            return Ok(());
        }

        // 2. Graceful fallback for headless Linux, WSL2, or tiling WMs without gnome-keyring
        self.used_fallback_vault.store(true, Ordering::Relaxed);
        self.save_fallback_secret(secret_key, plaintext)
    }

    pub fn get_secret(&self, secret_key: &str) -> Result<Option<String>, StorageError> {
        if let Ok(entry) = Entry::new(KEYRING_SERVICE, secret_key)
            && let Ok(pw) = entry.get_password()
        {
            return Ok(Some(pw));
        }
        self.used_fallback_vault.store(true, Ordering::Relaxed);
        self.get_fallback_secret(secret_key)
    }

    pub fn delete_secret(&self, secret_key: &str) -> Result<(), StorageError> {
        if let Ok(entry) = Entry::new(KEYRING_SERVICE, secret_key) {
            let _ = entry.delete_credential();
        }
        self.delete_fallback_secret(secret_key)
    }

    fn save_fallback_secret(&self, secret_key: &str, plaintext: &str) -> Result<(), StorageError> {
        let mut nonce_bytes = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);

        let ciphertext = self
            .fallback_cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: secret_key.as_bytes(),
                },
            )
            .map_err(|_| StorageError::Crypto)?;

        let conn = self.db()?;
        conn.execute(
            r#"
            INSERT INTO fallback_secrets (secret_key, nonce_b64, ciphertext_b64, updated_at)
            VALUES (?1, ?2, ?3, datetime('now'))
            ON CONFLICT(secret_key) DO UPDATE SET
                nonce_b64 = excluded.nonce_b64,
                ciphertext_b64 = excluded.ciphertext_b64,
                updated_at = datetime('now')
            "#,
            params![secret_key, B64.encode(nonce_bytes), B64.encode(ciphertext)],
        )?;
        Ok(())
    }

    fn get_fallback_secret(&self, secret_key: &str) -> Result<Option<String>, StorageError> {
        let conn = self.db()?;
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT nonce_b64, ciphertext_b64 FROM fallback_secrets WHERE secret_key = ?1",
                params![secret_key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((nonce_b64, cipher_b64)) = row else {
            return Ok(None);
        };
        let nonce_bytes = B64.decode(nonce_b64).map_err(|_| StorageError::Crypto)?;
        let cipher_bytes = B64.decode(cipher_b64).map_err(|_| StorageError::Crypto)?;
        if nonce_bytes.len() != 12 {
            return Err(StorageError::Crypto);
        }
        let nonce = Nonce::from_slice(&nonce_bytes);
        let plaintext_bytes = self
            .fallback_cipher
            .decrypt(
                nonce,
                Payload {
                    msg: cipher_bytes.as_ref(),
                    aad: secret_key.as_bytes(),
                },
            )
            .or_else(|err| {
                if self.legacy_fallback_key != self.fallback_key {
                    self.legacy_fallback_cipher
                        .decrypt(nonce, cipher_bytes.as_ref())
                } else {
                    Err(err)
                }
            })
            .map_err(|_| StorageError::Crypto)?;
        match String::from_utf8(plaintext_bytes) {
            Ok(secret) => Ok(Some(secret)),
            Err(err) => {
                let mut invalid = err.into_bytes();
                zeroize_bytes(&mut invalid);
                Err(StorageError::Crypto)
            }
        }
    }

    fn delete_fallback_secret(&self, secret_key: &str) -> Result<(), StorageError> {
        let conn = self.db()?;
        conn.execute(
            "DELETE FROM fallback_secrets WHERE secret_key = ?1",
            params![secret_key],
        )?;
        Ok(())
    }

    // ========================================================================
    // Local Mutation Audit Log (with undo support)
    // ========================================================================

    pub fn record_audit(
        &self,
        connection_id: &str,
        target_dn: &str,
        operation: &str,
        diff_ldif: &str,
    ) -> Result<(), StorageError> {
        self.record_audit_full(&NewAudit {
            connection_id,
            target_dn,
            operation,
            diff_ldif,
            before_ldif: None,
            after_ldif: None,
            undo_ldif: None,
        })
        .map(|_| ())
    }

    pub fn record_audit_full(&self, audit: &NewAudit<'_>) -> Result<i64, StorageError> {
        let conn = self.db()?;
        conn.execute(
            r#"
            INSERT INTO audit_log
                (connection_id, target_dn, operation, diff_ldif, before_ldif, after_ldif, undo_ldif)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                audit.connection_id,
                audit.target_dn,
                audit.operation,
                audit.diff_ldif,
                audit.before_ldif,
                audit.after_ldif,
                audit.undo_ldif,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn recent_audits(
        &self,
        connection_id: &str,
        limit: usize,
    ) -> Result<Vec<AuditLogEntry>, StorageError> {
        let conn = self.db()?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {AUDIT_COLUMNS} FROM audit_log WHERE connection_id = ?1 ORDER BY id DESC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![connection_id, limit as i64], audit_from_row)?;
        let mut entries = Vec::new();
        for item in rows {
            entries.push(item?);
        }
        Ok(entries)
    }

    pub fn get_audit(&self, id: i64) -> Result<Option<AuditDetail>, StorageError> {
        let conn = self.db()?;
        let detail = conn
            .query_row(
                &format!(
                    "SELECT {AUDIT_COLUMNS}, before_ldif, after_ldif, undo_ldif FROM audit_log WHERE id = ?1"
                ),
                params![id],
                |r| {
                    Ok(AuditDetail {
                        entry: audit_from_row(r)?,
                        before_ldif: r.get(8)?,
                        after_ldif: r.get(9)?,
                        undo_ldif: r.get(10)?,
                    })
                },
            )
            .optional()?;
        Ok(detail)
    }

    pub fn mark_audit_undone(&self, id: i64) -> Result<(), StorageError> {
        let conn = self.db()?;
        conn.execute(
            "UPDATE audit_log SET undone_at = datetime('now') WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    /// Atomically records an UNDO audit row and marks the original audit row as undone.
    pub fn record_undo_and_mark_undone(
        &self,
        original_id: i64,
        audit: &NewAudit<'_>,
    ) -> Result<i64, StorageError> {
        let mut conn = self.db()?;
        let tx = conn.transaction()?;
        tx.execute(
            r#"
            INSERT INTO audit_log
                (connection_id, target_dn, operation, diff_ldif, before_ldif, after_ldif, undo_ldif)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                audit.connection_id,
                audit.target_dn,
                audit.operation,
                audit.diff_ldif,
                audit.before_ldif,
                audit.after_ldif,
                audit.undo_ldif,
            ],
        )?;
        let undo_id = tx.last_insert_rowid();
        tx.execute(
            "UPDATE audit_log SET undone_at = datetime('now') WHERE id = ?1",
            params![original_id],
        )?;
        tx.commit()?;
        Ok(undo_id)
    }

    // ========================================================================
    // Saved Searches
    // ========================================================================

    pub fn save_search(&self, search: &SavedSearch) -> Result<(), StorageError> {
        let attributes_json = serde_json::to_string(&search.attributes)?;
        let conn = self.db()?;
        conn.execute(
            r#"
            INSERT INTO saved_searches (id, connection_id, name, base_dn, scope, filter, attributes_json)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                base_dn = excluded.base_dn,
                scope = excluded.scope,
                filter = excluded.filter,
                attributes_json = excluded.attributes_json
            "#,
            params![
                search.id,
                search.connection_id,
                search.name,
                search.base_dn,
                scope_to_str(search.scope),
                search.filter,
                attributes_json,
            ],
        )?;
        Ok(())
    }

    pub fn list_saved_searches(
        &self,
        connection_id: &str,
    ) -> Result<Vec<SavedSearch>, StorageError> {
        let conn = self.db()?;
        let mut stmt = conn.prepare(
            r#"
            SELECT id, connection_id, name, base_dn, scope, filter, attributes_json
            FROM saved_searches WHERE connection_id = ?1 ORDER BY name COLLATE NOCASE
            "#,
        )?;
        let rows = stmt.query_map(params![connection_id], |r| {
            let scope: String = r.get(4)?;
            Ok((
                SavedSearch {
                    id: r.get(0)?,
                    connection_id: r.get(1)?,
                    name: r.get(2)?,
                    base_dn: r.get(3)?,
                    scope: scope_from_str(&scope),
                    filter: r.get(5)?,
                    attributes: Vec::new(),
                },
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (mut search, attributes_json) = row?;
            search.attributes = serde_json::from_str(&attributes_json)?;
            out.push(search);
        }
        Ok(out)
    }

    pub fn delete_saved_search(&self, id: &str) -> Result<(), StorageError> {
        let conn = self.db()?;
        conn.execute("DELETE FROM saved_searches WHERE id = ?1", params![id])?;
        Ok(())
    }
}

fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    decl: &str,
) -> Result<(), StorageError> {
    // Table/column names are compile-time constants, never user input.
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    let mut columns = Vec::new();
    for name in rows {
        columns.push(name?);
    }
    drop(stmt);
    if !columns.iter().any(|c| c.eq_ignore_ascii_case(column)) {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl};"))?;
    }
    Ok(())
}

fn security_to_str(security: &SecurityMode) -> &'static str {
    match security {
        SecurityMode::Plain => "plain",
        SecurityMode::StartTls => "startTls",
        SecurityMode::Ldaps => "ldaps",
    }
}

fn profile_from_row(row: &Row<'_>) -> rusqlite::Result<ConnectionProfile> {
    let sec_raw: String = row.get(4)?;
    let security = match sec_raw.as_str() {
        "startTls" => SecurityMode::StartTls,
        "ldaps" => SecurityMode::Ldaps,
        _ => SecurityMode::Plain,
    };
    Ok(ConnectionProfile {
        id: row.get(0)?,
        name: row.get(1)?,
        host: row.get(2)?,
        port: row.get(3)?,
        security,
        trust_self_signed: row.get::<_, i32>(5)? != 0,
        custom_ca_pem: row.get(6)?,
        bind_dn: row.get(7)?,
        base_dn: row.get(8)?,
        page_size: row.get(9)?,
        read_only: row.get::<_, i32>(10)? != 0,
    })
}

fn audit_from_row(r: &Row<'_>) -> rusqlite::Result<AuditLogEntry> {
    Ok(AuditLogEntry {
        id: r.get(0)?,
        timestamp_utc: r.get(1)?,
        connection_id: r.get(2)?,
        target_dn: r.get(3)?,
        operation: r.get(4)?,
        diff_ldif: r.get(5)?,
        undo_available: r.get(6)?,
        undone: r.get(7)?,
    })
}

fn scope_to_str(scope: SearchScope) -> &'static str {
    match scope {
        SearchScope::Base => "base",
        SearchScope::OneLevel => "oneLevel",
        SearchScope::Subtree => "subtree",
    }
}

fn scope_from_str(raw: &str) -> SearchScope {
    match raw {
        "base" => SearchScope::Base,
        "oneLevel" => SearchScope::OneLevel,
        _ => SearchScope::Subtree,
    }
}

/// Loads or creates a random 32-byte per-installation fallback vault key next to `db_path`.
/// Uses an in-memory random key for `:memory:` databases or paths without an existing parent dir.
fn load_or_create_fallback_key(db_path: &Path) -> [u8; 32] {
    let mut key = [0u8; 32];
    let is_memory = db_path == Path::new(":memory:") || db_path.as_os_str().is_empty();
    let Some(parent) = (!is_memory).then(|| db_path.parent()).flatten() else {
        rand::thread_rng().fill_bytes(&mut key);
        return key;
    };
    if !parent.as_os_str().is_empty() && !parent.exists() {
        rand::thread_rng().fill_bytes(&mut key);
        return key;
    }

    let key_path = db_path.with_file_name("dirlite.vault.key");
    if let Ok(mut bytes) = std::fs::read(&key_path) {
        let valid_len = bytes.len() == 32;
        if valid_len {
            key.copy_from_slice(&bytes);
        }
        zeroize_bytes(&mut bytes);
        if valid_len {
            return key;
        }
    }

    rand::thread_rng().fill_bytes(&mut key);

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        if !parent.as_os_str().is_empty() && !parent.exists() {
            let _ = std::fs::create_dir_all(parent);
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&key_path)
        {
            let _ = file.write_all(&key);
            let _ = std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = std::fs::write(&key_path, key);
    }

    key
}

/// Legacy deterministic 256-bit machine/user-scoped fallback key, kept ONLY for read-only
/// migration of pre-existing fallback vault rows encrypted before `dirlite.vault.key`.
fn derive_machine_fallback_key(db_path: &Path) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"dirlite-fallback-vault-v1:");
    hasher.update(db_path.to_string_lossy().as_bytes());
    for env_var in [
        "USER",
        "USERNAME",
        "LOGNAME",
        "HOME",
        "USERPROFILE",
        "HOSTNAME",
        "COMPUTERNAME",
    ] {
        if let Ok(val) = std::env::var(env_var) {
            hasher.update(env_var.as_bytes());
            hasher.update(b"=");
            hasher.update(val.as_bytes());
            hasher.update(b";");
        }
    }
    // Include Linux /etc/machine-id if present
    if let Ok(machine_id) = std::fs::read_to_string("/etc/machine-id") {
        hasher.update(machine_id.trim().as_bytes());
    }
    let result = hasher.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&result);
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile() -> ConnectionProfile {
        ConnectionProfile {
            id: "prof-1".into(),
            name: "Prod AD".into(),
            host: "ad.corp.local".into(),
            port: 636,
            security: SecurityMode::Ldaps,
            trust_self_signed: false,
            custom_ca_pem: None,
            bind_dn: Some("cn=admin,dc=corp,dc=local".into()),
            base_dn: Some("dc=corp,dc=local".into()),
            page_size: 500,
            read_only: true,
        }
    }

    #[test]
    fn test_profile_crud_and_audit_log() {
        let store = AppStorage::open(Path::new(":memory:")).expect("open in-memory sqlite");
        let profile = sample_profile();
        store.upsert_profile(&profile).unwrap();
        let list = store.list_profiles().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Prod AD");
        assert!(list[0].read_only);
        assert_eq!(list[0].security, SecurityMode::Ldaps);
        let fetched = store
            .get_profile("prof-1")
            .unwrap()
            .expect("profile exists");
        assert_eq!(fetched.port, 636);
        assert!(store.get_profile("missing").unwrap().is_none());
        store
            .record_audit(
                "prof-1",
                "cn=Jane,dc=corp,dc=local",
                "MODIFY",
                "replace: mail",
            )
            .unwrap();
        let logs = store.recent_audits("prof-1", 10).unwrap();
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].operation, "MODIFY");
        assert!(!logs[0].undo_available);
    }

    #[test]
    fn test_encrypted_fallback_vault_roundtrip() {
        let store = AppStorage::open(Path::new(":memory:")).expect("open in-memory sqlite");
        store
            .save_fallback_secret("conn:prof-1", "SuperSecretBindPass!")
            .unwrap();
        let retrieved = store.get_fallback_secret("conn:prof-1").unwrap();
        assert_eq!(retrieved.as_deref(), Some("SuperSecretBindPass!"));
        store.delete_fallback_secret("conn:prof-1").unwrap();
        assert_eq!(store.get_fallback_secret("conn:prof-1").unwrap(), None);
    }

    #[test]
    fn test_audit_detail_and_undo_flags() {
        let store = AppStorage::open(Path::new(":memory:")).unwrap();
        let id = store
            .record_audit_full(&NewAudit {
                connection_id: "prof-1",
                target_dn: "cn=A,dc=corp",
                operation: "ADD",
                diff_ldif: "dn: cn=A,dc=corp\nchangetype: add\n",
                before_ldif: None,
                after_ldif: Some("dn: cn=A,dc=corp\ncn: A\n"),
                undo_ldif: Some("dn: cn=A,dc=corp\nchangetype: delete\n"),
            })
            .unwrap();
        let logs = store.recent_audits("prof-1", 10).unwrap();
        assert!(logs[0].undo_available);
        assert!(!logs[0].undone);
        store.mark_audit_undone(id).unwrap();
        let detail = store.get_audit(id).unwrap().expect("audit exists");
        assert!(detail.entry.undone);
        assert!(detail.before_ldif.is_none());
        assert!(detail.undo_ldif.unwrap().contains("changetype: delete"));
        assert!(store.get_audit(id + 100).unwrap().is_none());
    }

    #[test]
    fn test_saved_search_roundtrip() {
        let store = AppStorage::open(Path::new(":memory:")).unwrap();
        let mut search = SavedSearch {
            id: "s1".into(),
            connection_id: "prof-1".into(),
            name: "Disabled users".into(),
            base_dn: "dc=corp,dc=local".into(),
            scope: SearchScope::Subtree,
            filter: "(userAccountControl:1.2.840.113556.1.4.803:=2)".into(),
            attributes: vec!["cn".into(), "mail".into()],
        };
        store.save_search(&search).unwrap();
        search.name = "Disabled accounts".into();
        store.save_search(&search).unwrap();
        let list = store.list_saved_searches("prof-1").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Disabled accounts");
        assert_eq!(list[0].attributes, vec!["cn", "mail"]);
        assert_eq!(list[0].scope, SearchScope::Subtree);
        store.delete_saved_search("s1").unwrap();
        assert!(store.list_saved_searches("prof-1").unwrap().is_empty());
    }

    #[test]
    fn test_fallback_vault_rejects_cross_profile_aad_swap() {
        let store = AppStorage::open(Path::new(":memory:")).expect("open in-memory sqlite");
        store.save_fallback_secret("profile-a", "SecretA").unwrap();
        store.save_fallback_secret("profile-b", "SecretB").unwrap();

        {
            let conn = store.db().unwrap();
            let (nonce_a, cipher_a): (String, String) = conn
                .query_row(
                    "SELECT nonce_b64, ciphertext_b64 FROM fallback_secrets WHERE secret_key = ?1",
                    params!["profile-a"],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            let (nonce_b, cipher_b): (String, String) = conn
                .query_row(
                    "SELECT nonce_b64, ciphertext_b64 FROM fallback_secrets WHERE secret_key = ?1",
                    params!["profile-b"],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            conn.execute(
                "UPDATE fallback_secrets SET nonce_b64 = ?1, ciphertext_b64 = ?2 WHERE secret_key = ?3",
                params![nonce_b, cipher_b, "profile-a"],
            )
            .unwrap();
            conn.execute(
                "UPDATE fallback_secrets SET nonce_b64 = ?1, ciphertext_b64 = ?2 WHERE secret_key = ?3",
                params![nonce_a, cipher_a, "profile-b"],
            )
            .unwrap();
        }

        assert!(matches!(
            store.get_fallback_secret("profile-a"),
            Err(StorageError::Crypto)
        ));
    }

    #[test]
    fn test_fallback_vault_persists_random_key_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("dirlite.db");
        let key_path = dir.path().join("dirlite.vault.key");

        {
            let store = AppStorage::open(&db_path).unwrap();
            store
                .save_fallback_secret("conn:prof-persist", "PersistSecret!")
                .unwrap();
        }

        assert!(key_path.exists());
        assert_eq!(std::fs::read(&key_path).unwrap().len(), 32);

        {
            let store = AppStorage::open(&db_path).unwrap();
            let retrieved = store.get_fallback_secret("conn:prof-persist").unwrap();
            assert_eq!(retrieved.as_deref(), Some("PersistSecret!"));
        }
    }

    #[test]
    fn test_zeroize_bytes_clears_buffer() {
        let mut buf = vec![0xAAu8, 0x55, 0xFF, 0x01, 0x42];
        zeroize_bytes(&mut buf);
        assert!(buf.iter().all(|&b| b == 0));
    }

    #[test]
    fn test_migrations_are_idempotent_on_disk() {
        let path = std::env::temp_dir().join(format!("dirlite-test-{}.db", uuid::Uuid::new_v4()));
        {
            let store = AppStorage::open(&path).unwrap();
            store.record_audit("p", "cn=x", "MODIFY", "x").unwrap();
        }
        {
            let store = AppStorage::open(&path).unwrap();
            assert_eq!(store.recent_audits("p", 10).unwrap().len(), 1);
            let version: i64 = store
                .db()
                .unwrap()
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert_eq!(version, SCHEMA_VERSION);
        }
        let _ = std::fs::remove_file(&path);
        for suffix in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }
}
