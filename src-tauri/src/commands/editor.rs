use super::error::{CmdError, CmdResult};
use crate::import;
use crate::ldap::{
    SessionPool, build_rdn, extract_first_rdn, parent_dn, split_rdn_components, validate_dn,
};
use crate::ldif::LdifRecord;
use crate::models::{AttrMod, DnParts, LdifAttr};
use crate::mutate::{self, ChangeError};
use crate::storage::{AppStorage, AuditLogEntry};
use tauri::State;

impl From<ChangeError> for CmdError {
    fn from(err: ChangeError) -> Self {
        match err {
            ChangeError::Dir(e) => e.into(),
            ChangeError::Storage(e) => e.into(),
            ChangeError::AuditAfterWrite(e) => CmdError::new(
                "storage",
                format!("The directory change succeeded, but updating the audit log failed: {e}"),
            ),
        }
    }
}

fn compose_child_dn(parent_dn: &str, rdn_attr: &str, rdn_value: &str) -> CmdResult<String> {
    let rdn = build_rdn(rdn_attr, rdn_value)?;
    let parent = parent_dn.trim();
    Ok(if parent.is_empty() {
        rdn
    } else {
        format!("{rdn},{parent}")
    })
}

/// Saves inline edits; returns the audit id.
/// When `expected` is provided, verifies those attributes have not changed on the server since
/// the editor loaded them.
#[tauri::command]
pub async fn modify_entry(
    pool: State<'_, SessionPool>,
    storage: State<'_, AppStorage>,
    conn_id: String,
    dn: String,
    mods: Vec<AttrMod>,
    expected: Option<Vec<LdifAttr>>,
) -> CmdResult<i64> {
    pool.ensure_writable(&conn_id)?;
    if let Some(expected) = expected.as_deref() {
        mutate::verify_expected_attrs(&pool, &conn_id, &dn, expected).await?;
    }
    let record = LdifRecord::Modify { dn, mods };
    Ok(mutate::execute_with_audit(&pool, &storage, &conn_id, &record, None, true).await?)
}

/// RFC 4514-escaped child DN preview (pure).
#[tauri::command]
pub async fn build_child_dn(
    parent_dn: String,
    rdn_attr: String,
    rdn_value: String,
) -> CmdResult<String> {
    compose_child_dn(&parent_dn, &rdn_attr, &rdn_value)
}

/// Unescaped RDN attribute/value and parent of a DN (pure).
#[tauri::command]
pub async fn describe_dn(dn: String) -> CmdResult<DnParts> {
    validate_dn(&dn)?;
    let (rdn_attr, rdn_value) = split_rdn_components(&extract_first_rdn(&dn))
        .into_iter()
        .next()
        .ok_or_else(|| CmdError::new("invalidInput", format!("Cannot parse the RDN of '{dn}'")))?;
    Ok(DnParts {
        rdn_attr,
        rdn_value,
        parent_dn: parent_dn(&dn),
    })
}

/// Creates a child entry; the RDN is escaped in Rust. Returns the new DN.
#[tauri::command]
pub async fn create_entry(
    pool: State<'_, SessionPool>,
    storage: State<'_, AppStorage>,
    conn_id: String,
    parent_dn: String,
    rdn_attr: String,
    rdn_value: String,
    attributes: Vec<LdifAttr>,
) -> CmdResult<String> {
    pool.ensure_writable(&conn_id)?;
    let dn = compose_child_dn(&parent_dn, &rdn_attr, &rdn_value)?;
    let record = LdifRecord::Add {
        dn: dn.clone(),
        attrs: attributes,
    };
    mutate::execute_with_audit(&pool, &storage, &conn_id, &record, None, true).await?;
    Ok(dn)
}

/// Number of entries in the subtree (inclusive), shown in the delete confirmation.
#[tauri::command]
pub async fn count_subtree(
    pool: State<'_, SessionPool>,
    conn_id: String,
    dn: String,
) -> CmdResult<usize> {
    Ok(pool.list_subtree_dns(&conn_id, &dn).await?.len())
}

/// Deletes an entry (or its whole subtree when `expected_count > 1`). Returns entries deleted.
#[tauri::command]
pub async fn delete_entry(
    pool: State<'_, SessionPool>,
    storage: State<'_, AppStorage>,
    conn_id: String,
    dn: String,
    expected_count: usize,
) -> CmdResult<u64> {
    pool.ensure_writable(&conn_id)?;
    Ok(mutate::delete_with_audit(&pool, &storage, &conn_id, &dn, expected_count).await?)
}

/// Rename and/or move (ModifyDN). Returns the new DN.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn rename_entry(
    pool: State<'_, SessionPool>,
    storage: State<'_, AppStorage>,
    conn_id: String,
    dn: String,
    new_rdn_attr: String,
    new_rdn_value: String,
    delete_old_rdn: bool,
    new_parent: Option<String>,
) -> CmdResult<String> {
    pool.ensure_writable(&conn_id)?;
    let new_rdn = build_rdn(&new_rdn_attr, &new_rdn_value)?;
    let new_superior = new_parent
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty() && parent_dn(&dn).as_deref() != Some(p.as_str()));
    let record = LdifRecord::ModDn {
        dn: dn.clone(),
        new_rdn: new_rdn.clone(),
        delete_old_rdn,
        new_superior: new_superior.clone(),
    };
    mutate::execute_with_audit(&pool, &storage, &conn_id, &record, None, true).await?;
    Ok(import::moddn_target(&dn, &new_rdn, new_superior.as_deref()))
}

#[tauri::command]
pub async fn list_audit(
    storage: State<'_, AppStorage>,
    conn_id: String,
    limit: usize,
) -> CmdResult<Vec<AuditLogEntry>> {
    Ok(storage.recent_audits(&conn_id, limit.clamp(1, 1000))?)
}

/// Applies the stored inverse of an audited change; returns the new audit id.
#[tauri::command]
pub async fn undo_audit(
    pool: State<'_, SessionPool>,
    storage: State<'_, AppStorage>,
    conn_id: String,
    audit_id: i64,
) -> CmdResult<i64> {
    pool.ensure_writable(&conn_id)?;
    Ok(mutate::undo_audit(&pool, &storage, &conn_id, audit_id).await?)
}
