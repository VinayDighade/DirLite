//! Write orchestration: create, delete, ModifyDN, audited changes, LDIF apply, and undo.
//! Every write goes through `SessionPool::with_write`, which enforces the Read-Only Lock first (G3.6).

use crate::import::{self, PlannedRecord, Snapshot, find_attr};
use crate::ldap::{
    DirError, OP_TIMEOUT, SessionPool, dn_depth, extract_first_rdn, is_protected, normalize_dn,
    parent_dn, split_rdn_components, validate_attribute_name, validate_dn,
};
use crate::ldif::{self, LdifRecord};
use crate::models::{ApplyFailure, ApplyReport, LdifAttr, RawValue};
use crate::search;
use crate::storage::{AppStorage, NewAudit, StorageError};
use ldap3::Scope;
use std::collections::{HashMap, HashSet};
use thiserror::Error;

pub const MAX_SUBTREE_ENTRIES: usize = 50_000;
pub const MAX_IMPORT_RECORDS: usize = 10_000;

#[derive(Debug, Error)]
pub enum ChangeError {
    #[error(transparent)]
    Dir(#[from] DirError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("The directory change succeeded, but updating the audit log failed: {0}")]
    AuditAfterWrite(StorageError),
}

impl SessionPool {
    /// Non-operational attributes of `dn`, or `None` if the entry does not exist (rc=32).
    pub async fn read_snapshot(
        &self,
        conn_id: &str,
        dn: &str,
    ) -> Result<Option<Snapshot>, DirError> {
        match self.get_entry(conn_id, dn, false).await {
            Ok(attrs) if attrs.is_empty() => Ok(None),
            Ok(attrs) => Ok(Some(
                attrs
                    .into_iter()
                    .filter(|a| !a.is_operational)
                    .map(|a| LdifAttr {
                        name: a.name,
                        values: a.values.into_iter().map(|v| v.raw).collect(),
                    })
                    .collect(),
            )),
            Err(e) if e.ldap_code() == Some(32) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Adds an entry. Naming (RDN) values are added automatically if missing.
    pub async fn create_entry(
        &self,
        conn_id: &str,
        dn: &str,
        attrs: Vec<LdifAttr>,
    ) -> Result<(), DirError> {
        validate_dn(dn)?;
        let mut attrs = attrs;
        for a in &attrs {
            validate_attribute_name(&a.name)?;
        }
        if !attrs
            .iter()
            .any(|a| a.name.eq_ignore_ascii_case("objectClass") && !a.values.is_empty())
        {
            return Err(DirError::InvalidInput("objectClass is required".into()));
        }
        for (name, value) in split_rdn_components(&extract_first_rdn(dn)) {
            let pos = attrs
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(&name));
            match pos {
                Some(i) => {
                    let present = attrs[i]
                        .values
                        .iter()
                        .any(|v| matches!(v, RawValue::Text(t) if t.eq_ignore_ascii_case(&value)));
                    if !present {
                        attrs[i].values.push(RawValue::Text(value));
                    }
                }
                None => attrs.push(LdifAttr {
                    name,
                    values: vec![RawValue::Text(value)],
                }),
            }
        }
        attrs.retain(|a| !a.values.is_empty());
        let attrs = &attrs;
        self.with_write(conn_id, move |mut s| async move {
            let schema = s.schema.load_full();
            if let Some(bad) = attrs.iter().find(|a| is_protected(&schema, &a.name)) {
                return Err(DirError::ProtectedAttribute(bad.name.clone()));
            }
            let payload: Vec<(Vec<u8>, HashSet<Vec<u8>>)> = attrs
                .iter()
                .map(|a| {
                    (
                        a.name.clone().into_bytes(),
                        a.values.iter().map(|v| v.as_bytes().to_vec()).collect(),
                    )
                })
                .collect();
            s.ldap
                .with_timeout(OP_TIMEOUT)
                .add(dn, payload)
                .await?
                .success()?;
            Ok(())
        })
        .await
    }

    pub async fn delete_single(&self, conn_id: &str, dn: &str) -> Result<(), DirError> {
        validate_dn(dn)?;
        self.with_write(conn_id, move |mut s| async move {
            s.ldap
                .with_timeout(OP_TIMEOUT)
                .delete(dn)
                .await?
                .success()?;
            Ok(())
        })
        .await
    }

    /// All DNs of the subtree rooted at `base` (inclusive), deepest first.
    pub async fn list_subtree_dns(
        &self,
        conn_id: &str,
        base: &str,
    ) -> Result<Vec<String>, DirError> {
        validate_dn(base)?;
        let mut dns =
            search::collect_dns(self, conn_id, base, Scope::Subtree, MAX_SUBTREE_ENTRIES).await?;
        dns.sort_by_key(|dn| std::cmp::Reverse(dn_depth(dn)));
        Ok(dns)
    }

    /// ModifyDN with an already-escaped `new_rdn` (compose it with `ldap::build_rdn`). Returns the new DN.
    pub async fn rename_entry(
        &self,
        conn_id: &str,
        dn: &str,
        new_rdn: &str,
        delete_old_rdn: bool,
        new_parent: Option<&str>,
    ) -> Result<String, DirError> {
        validate_dn(dn)?;
        if let Some(parent) = new_parent {
            validate_dn(parent)?;
        }
        let trimmed_rdn = new_rdn.trim();
        let rdn_parts = split_rdn_components(trimmed_rdn);
        if trimmed_rdn.is_empty()
            || import::has_unescaped_comma(trimmed_rdn)
            || rdn_parts.is_empty()
        {
            return Err(DirError::InvalidInput(format!("Invalid RDN '{new_rdn}'")));
        }
        for (attr, val) in &rdn_parts {
            validate_attribute_name(attr)?;
            if val.is_empty() {
                return Err(DirError::InvalidInput(format!("Invalid RDN '{new_rdn}'")));
            }
        }
        let old_rdn_parts = if delete_old_rdn {
            split_rdn_components(&extract_first_rdn(dn))
        } else {
            Vec::new()
        };
        let current_parent = parent_dn(dn).map(|p| normalize_dn(&p));
        let new_superior =
            new_parent.filter(|p| current_parent.as_deref() != Some(normalize_dn(p).as_str()));
        self.with_write(conn_id, move |mut s| {
            let rdn_parts = rdn_parts.clone();
            let old_rdn_parts = old_rdn_parts.clone();
            async move {
                let schema = s.schema.load_full();
                for (attr, _) in rdn_parts.iter().chain(old_rdn_parts.iter()) {
                    if is_protected(&schema, attr) {
                        return Err(DirError::ProtectedAttribute(attr.clone()));
                    }
                }
                s.ldap
                    .with_timeout(OP_TIMEOUT)
                    .modifydn(dn, new_rdn, delete_old_rdn, new_superior)
                    .await?
                    .success()?;
                Ok(())
            }
        })
        .await?;
        Ok(import::moddn_target(dn, new_rdn, new_superior))
    }
}

/// Executes one record through the guarded pool operations; returns the entry DN afterwards.
pub async fn execute_record(
    pool: &SessionPool,
    conn_id: &str,
    record: &LdifRecord,
) -> Result<String, DirError> {
    match record {
        LdifRecord::Content { dn, attrs } | LdifRecord::Add { dn, attrs } => {
            pool.create_entry(conn_id, dn, attrs.clone()).await?;
            Ok(dn.clone())
        }
        LdifRecord::Delete { dn } => {
            pool.delete_single(conn_id, dn).await?;
            Ok(dn.clone())
        }
        LdifRecord::Modify { dn, mods } => {
            pool.modify_entry(conn_id, dn, mods.clone()).await?;
            Ok(dn.clone())
        }
        LdifRecord::ModDn {
            dn,
            new_rdn,
            delete_old_rdn,
            new_superior,
        } => {
            pool.rename_entry(
                conn_id,
                dn,
                new_rdn,
                *delete_old_rdn,
                new_superior.as_deref(),
            )
            .await
        }
    }
}

fn operation_label(record: &LdifRecord) -> &'static str {
    match record {
        LdifRecord::Content { .. } | LdifRecord::Add { .. } => "ADD",
        LdifRecord::Delete { .. } => "DELETE",
        LdifRecord::Modify { .. } => "MODIFY",
        LdifRecord::ModDn { .. } => "MODDN",
    }
}

/// Applies one record with before/after snapshots and writes an audit row (with undo LDIF when
/// `undoable`). Returns the audit id.
pub async fn execute_with_audit(
    pool: &SessionPool,
    storage: &AppStorage,
    conn_id: &str,
    record: &LdifRecord,
    label: Option<&str>,
    undoable: bool,
) -> Result<i64, ChangeError> {
    pool.ensure_writable(conn_id)?;
    let dn = record.dn().to_string();
    let before = match record {
        LdifRecord::Content { .. } | LdifRecord::Add { .. } => None,
        _ => pool.read_snapshot(conn_id, &dn).await?,
    };
    let target = execute_record(pool, conn_id, record).await?;
    // The write succeeded; a failed re-read must not turn it into an error.
    let after = match record {
        LdifRecord::Delete { .. } => None,
        _ => pool.read_snapshot(conn_id, &target).await.unwrap_or(None),
    };
    let undo = if undoable {
        import::undo_for(record, before.as_deref())
    } else {
        None
    };
    let diff = ldif::record_to_ldif(record);
    let before_ldif = before.as_ref().map(|b| ldif::entry_to_ldif(&dn, b));
    let after_ldif = after.as_ref().map(|a| ldif::entry_to_ldif(&target, a));
    let undo_ldif = undo.as_ref().map(ldif::record_to_ldif);
    let id = storage
        .record_audit_full(&NewAudit {
            connection_id: conn_id,
            target_dn: &dn,
            operation: label.unwrap_or(operation_label(record)),
            diff_ldif: &diff,
            before_ldif: before_ldif.as_deref(),
            after_ldif: after_ldif.as_deref(),
            undo_ldif: undo_ldif.as_deref(),
        })
        .map_err(ChangeError::AuditAfterWrite)?;
    Ok(id)
}

/// Deletes `dn` and its descendants deepest-first, auditing every entry. `expected_count` must match
/// the number of entries the user confirmed, otherwise nothing is deleted.
pub async fn delete_with_audit(
    pool: &SessionPool,
    storage: &AppStorage,
    conn_id: &str,
    dn: &str,
    expected_count: usize,
) -> Result<u64, ChangeError> {
    pool.ensure_writable(conn_id)?;
    let dns = pool.list_subtree_dns(conn_id, dn).await?;
    if dns.len() != expected_count {
        return Err(DirError::InvalidInput(format!(
            "The subtree changed since confirmation (expected {expected_count} entries, found {}). Review and confirm again.",
            dns.len()
        ))
        .into());
    }
    let mut deleted = 0u64;
    for target in dns {
        let record = LdifRecord::Delete { dn: target };
        match execute_with_audit(pool, storage, conn_id, &record, None, true).await {
            Ok(_) => deleted += 1,
            Err(ChangeError::Dir(e)) if e.ldap_code() == Some(32) => {}
            Err(e) if deleted == 0 => return Err(e),
            Err(e) => {
                return Err(DirError::PartialFailure {
                    deleted,
                    message: e.to_string(),
                }
                .into());
            }
        }
    }
    Ok(deleted)
}

/// Dry-run output plus the directory snapshots observed during planning so apply can detect
/// concurrent external edits.
#[derive(Debug, Clone)]
pub struct PlannedImport {
    pub records: Vec<PlannedRecord>,
    pub snapshots: HashMap<String, Option<Snapshot>>,
}

/// Dry run: prefetches snapshots of every referenced DN and plans the records (no writes).
pub async fn plan_import(
    pool: &SessionPool,
    conn_id: &str,
    records: Vec<LdifRecord>,
) -> Result<Vec<PlannedRecord>, DirError> {
    Ok(plan_import_with_snapshots(pool, conn_id, records)
        .await?
        .records)
}

/// Dry run returning both the planned records and the normalized DN snapshots observed.
pub async fn plan_import_with_snapshots(
    pool: &SessionPool,
    conn_id: &str,
    records: Vec<LdifRecord>,
) -> Result<PlannedImport, DirError> {
    if records.len() > MAX_IMPORT_RECORDS {
        return Err(DirError::InvalidInput(format!(
            "The LDIF has {} records; the dry-run limit is {MAX_IMPORT_RECORDS}",
            records.len()
        )));
    }
    let mut existing = HashMap::new();
    for dn in import::referenced_dns(&records) {
        let snapshot = pool.read_snapshot(conn_id, &dn).await?;
        existing.insert(normalize_dn(&dn), snapshot);
    }
    let schema = pool.schema(conn_id)?;
    let protected = |name: &str| is_protected(&schema, name);
    let planned = import::plan(records, &existing, &protected);
    Ok(PlannedImport {
        records: planned,
        snapshots: existing,
    })
}

/// Applies a stored plan in order, stopping at the first failure.
pub async fn apply_plan(
    pool: &SessionPool,
    storage: &AppStorage,
    conn_id: &str,
    records: Vec<PlannedRecord>,
    skip_conflicts: bool,
) -> Result<ApplyReport, ChangeError> {
    apply_plan_with_snapshots(pool, storage, conn_id, records, None, skip_conflicts).await
}

/// Applies a stored plan in order, verifying referenced DNs against `expected` snapshots when
/// supplied so concurrent changes made after the dry run are rejected.
pub async fn apply_plan_with_snapshots(
    pool: &SessionPool,
    storage: &AppStorage,
    conn_id: &str,
    records: Vec<PlannedRecord>,
    mut expected: Option<HashMap<String, Option<Snapshot>>>,
    skip_conflicts: bool,
) -> Result<ApplyReport, ChangeError> {
    pool.ensure_writable(conn_id)?;
    let conflicts = records.iter().filter(|r| r.view.conflict.is_some()).count();
    if conflicts > 0 && !skip_conflicts {
        return Err(DirError::InvalidInput(format!(
            "{conflicts} record(s) have conflicts; enable 'Skip conflicting records' or fix the LDIF"
        ))
        .into());
    }
    let mut report = ApplyReport::default();
    for planned in records {
        if planned.view.conflict.is_some() {
            report.skipped += 1;
            continue;
        }
        if let Some(snapshots) = expected.as_ref() {
            let dn = planned.record.dn();
            let norm = normalize_dn(dn);
            if let Some(exp) = snapshots.get(&norm) {
                let current = pool.read_snapshot(conn_id, dn).await?;
                if !same_optional_snapshot(exp.as_deref(), current.as_deref()) {
                    report.failed = Some(ApplyFailure {
                        index: planned.view.index,
                        dn: planned.view.dn.clone(),
                        message: "The entry changed since the dry run; run the dry run again"
                            .into(),
                    });
                    break;
                }
            }
            if let LdifRecord::ModDn {
                dn,
                new_rdn,
                new_superior,
                ..
            } = &planned.record
            {
                let target_dn = import::moddn_target(dn, new_rdn, new_superior.as_deref());
                let norm_target = normalize_dn(&target_dn);
                if let Some(exp_target) = snapshots.get(&norm_target) {
                    let current_target = pool.read_snapshot(conn_id, &target_dn).await?;
                    if !same_optional_snapshot(exp_target.as_deref(), current_target.as_deref()) {
                        report.failed = Some(ApplyFailure {
                            index: planned.view.index,
                            dn: planned.view.dn.clone(),
                            message:
                                "The target DN changed since the dry run; run the dry run again"
                                    .into(),
                        });
                        break;
                    }
                }
            }
        }
        let label = format!("LDIF_{}", operation_label(&planned.record));
        match execute_with_audit(pool, storage, conn_id, &planned.record, Some(&label), true).await
        {
            Ok(id) => {
                report.applied += 1;
                report.audit_ids.push(id);
                if let Some(snapshots) = expected.as_mut() {
                    match &planned.record {
                        LdifRecord::Delete { dn } => {
                            snapshots.insert(normalize_dn(dn), None);
                        }
                        LdifRecord::ModDn {
                            dn,
                            new_rdn,
                            new_superior,
                            ..
                        } => {
                            let target_dn =
                                import::moddn_target(dn, new_rdn, new_superior.as_deref());
                            let after = pool
                                .read_snapshot(conn_id, &target_dn)
                                .await
                                .unwrap_or(None);
                            snapshots.insert(normalize_dn(dn), None);
                            snapshots.insert(normalize_dn(&target_dn), after);
                        }
                        other => {
                            let dn = other.dn();
                            let after = pool.read_snapshot(conn_id, dn).await.unwrap_or(None);
                            snapshots.insert(normalize_dn(dn), after);
                        }
                    }
                }
            }
            Err(e) => {
                report.failed = Some(ApplyFailure {
                    index: planned.view.index,
                    dn: planned.view.dn.clone(),
                    message: e.to_string(),
                });
                break;
            }
        }
    }
    Ok(report)
}

fn same_values(a: Option<&LdifAttr>, b: Option<&LdifAttr>) -> bool {
    let set = |x: Option<&LdifAttr>| -> HashSet<Vec<u8>> {
        x.map(|attr| attr.values.iter().map(|v| v.as_bytes().to_vec()).collect())
            .unwrap_or_default()
    };
    set(a) == set(b)
}

fn same_snapshot(expected: &[LdifAttr], current: &[LdifAttr]) -> bool {
    let map = |attrs: &[LdifAttr]| -> HashMap<String, HashSet<Vec<u8>>> {
        attrs
            .iter()
            .filter(|a| !a.values.is_empty())
            .map(|a| {
                (
                    a.name.to_ascii_lowercase(),
                    a.values.iter().map(|v| v.as_bytes().to_vec()).collect(),
                )
            })
            .collect()
    };
    map(expected) == map(current)
}

fn same_optional_snapshot(expected: Option<&[LdifAttr]>, current: Option<&[LdifAttr]>) -> bool {
    match (expected, current) {
        (None, None) => true,
        (Some(a), Some(b)) => same_snapshot(a, b),
        _ => false,
    }
}

/// Checks that every attribute in `expected` still has the same values on the server.
pub async fn verify_expected_attrs(
    pool: &SessionPool,
    conn_id: &str,
    dn: &str,
    expected: &[LdifAttr],
) -> Result<(), DirError> {
    let Some(current) = pool.read_snapshot(conn_id, dn).await? else {
        return Err(DirError::InvalidInput(
            "The entry no longer exists; close the editor and refresh".into(),
        ));
    };
    for exp in expected {
        if !same_values(Some(exp), find_attr(&current, &exp.name)) {
            return Err(DirError::InvalidInput(format!(
                "'{}' changed since you opened the editor; close and refresh before saving",
                exp.name
            )));
        }
    }
    Ok(())
}

/// Pure helper that fails closed if the entry or its post-write snapshot cannot be verified.
fn verify_undo_snapshot(
    undo: &LdifRecord,
    current: Option<&[LdifAttr]>,
    after_ldif: Option<&str>,
) -> Result<(), DirError> {
    let expected_attrs =
        after_ldif.and_then(|text| match ldif::parse(text).ok()?.into_iter().next() {
            Some(LdifRecord::Content { attrs, .. }) => Some(attrs),
            _ => None,
        });
    match undo {
        LdifRecord::Add { .. } | LdifRecord::Content { .. } => {
            if current.is_some() {
                return Err(DirError::InvalidInput(
                    "The entry exists again; refusing to re-create it".into(),
                ));
            }
        }
        _ => {
            let Some(current) = current else {
                return Err(DirError::InvalidInput("The entry no longer exists".into()));
            };
            let Some(expected) = expected_attrs else {
                return Err(DirError::InvalidInput(
                    "Cannot verify whether the entry changed since this edit (missing post-write snapshot); refusing to undo"
                        .into(),
                ));
            };
            match undo {
                LdifRecord::Modify { mods, .. } => {
                    for m in mods {
                        if !same_values(find_attr(&expected, &m.name), find_attr(current, &m.name))
                        {
                            return Err(DirError::InvalidInput(format!(
                                "'{}' changed since this edit; refusing to undo",
                                m.name
                            )));
                        }
                    }
                }
                LdifRecord::Delete { .. } | LdifRecord::ModDn { .. }
                    if !same_snapshot(&expected, current) =>
                {
                    return Err(DirError::InvalidInput(
                        "The entry changed since this edit; refusing to undo".into(),
                    ));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// Refuses an undo if the entry no longer matches the state recorded right after the audited change.
async fn verify_unchanged(
    pool: &SessionPool,
    conn_id: &str,
    undo: &LdifRecord,
    after_ldif: Option<&str>,
) -> Result<(), DirError> {
    let current = pool.read_snapshot(conn_id, undo.dn()).await?;
    verify_undo_snapshot(undo, current.as_deref(), after_ldif)
}

/// Undoes an audited change by applying its stored inverse record (itself audited as "UNDO").
pub async fn undo_audit(
    pool: &SessionPool,
    storage: &AppStorage,
    conn_id: &str,
    audit_id: i64,
) -> Result<i64, ChangeError> {
    pool.ensure_writable(conn_id)?;
    let detail = storage
        .get_audit(audit_id)?
        .ok_or_else(|| DirError::InvalidInput(format!("Audit entry {audit_id} not found")))?;
    if detail.entry.connection_id != conn_id {
        return Err(
            DirError::InvalidInput("The audit entry belongs to another connection".into()).into(),
        );
    }
    if detail.entry.undone {
        return Err(DirError::InvalidInput("This change was already undone".into()).into());
    }
    let undo_text = detail
        .undo_ldif
        .as_deref()
        .ok_or_else(|| DirError::InvalidInput("This change cannot be undone".into()))?;
    let record = ldif::parse(undo_text)
        .map_err(|e| DirError::InvalidInput(format!("The stored undo record is invalid: {e}")))?
        .into_iter()
        .next()
        .ok_or_else(|| DirError::InvalidInput("The stored undo record is empty".into()))?;
    verify_unchanged(pool, conn_id, &record, detail.after_ldif.as_deref()).await?;
    let dn = record.dn().to_string();
    let before = match &record {
        LdifRecord::Content { .. } | LdifRecord::Add { .. } => None,
        _ => pool.read_snapshot(conn_id, &dn).await?,
    };
    let target = execute_record(pool, conn_id, &record).await?;
    // The write succeeded; a failed re-read must not turn it into an error.
    let after = match &record {
        LdifRecord::Delete { .. } => None,
        _ => pool.read_snapshot(conn_id, &target).await.unwrap_or(None),
    };
    let diff = ldif::record_to_ldif(&record);
    let before_ldif = before.as_ref().map(|b| ldif::entry_to_ldif(&dn, b));
    let after_ldif = after.as_ref().map(|a| ldif::entry_to_ldif(&target, a));
    let id = storage
        .record_undo_and_mark_undone(
            audit_id,
            &NewAudit {
                connection_id: conn_id,
                target_dn: &dn,
                operation: "UNDO",
                diff_ldif: &diff,
                before_ldif: before_ldif.as_deref(),
                after_ldif: after_ldif.as_deref(),
                undo_ldif: None,
            },
        )
        .map_err(ChangeError::AuditAfterWrite)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operation_labels() {
        assert_eq!(
            operation_label(&LdifRecord::Delete { dn: "cn=x".into() }),
            "DELETE"
        );
        assert_eq!(
            operation_label(&LdifRecord::ModDn {
                dn: "cn=x".into(),
                new_rdn: "cn=y".into(),
                delete_old_rdn: true,
                new_superior: None,
            }),
            "MODDN"
        );
    }

    #[test]
    fn value_set_comparison_ignores_order() {
        let a = LdifAttr {
            name: "mail".into(),
            values: vec![RawValue::Text("a".into()), RawValue::Text("b".into())],
        };
        let b = LdifAttr {
            name: "MAIL".into(),
            values: vec![RawValue::Text("b".into()), RawValue::Text("a".into())],
        };
        assert!(same_values(Some(&a), Some(&b)));
        assert!(!same_values(Some(&a), None));
        assert!(same_values(None, None));
    }

    #[test]
    fn snapshot_comparison_ignores_order_and_case() {
        let a = vec![
            LdifAttr {
                name: "cn".into(),
                values: vec![RawValue::Text("Alice".into())],
            },
            LdifAttr {
                name: "mail".into(),
                values: vec![RawValue::Text("a@x".into()), RawValue::Text("b@x".into())],
            },
        ];
        let b = vec![
            LdifAttr {
                name: "MAIL".into(),
                values: vec![RawValue::Text("b@x".into()), RawValue::Text("a@x".into())],
            },
            LdifAttr {
                name: "CN".into(),
                values: vec![RawValue::Text("Alice".into())],
            },
        ];
        let c = vec![LdifAttr {
            name: "cn".into(),
            values: vec![RawValue::Text("Bob".into())],
        }];
        assert!(same_snapshot(&a, &b));
        assert!(!same_snapshot(&a, &c));
        assert!(same_optional_snapshot(Some(&a), Some(&b)));
        assert!(same_optional_snapshot(None, None));
        assert!(!same_optional_snapshot(Some(&a), None));
    }

    #[test]
    fn undo_snapshot_verification_fails_closed_without_after_ldif() {
        let base = vec![
            LdifAttr {
                name: "cn".into(),
                values: vec![RawValue::Text("Alice".into())],
            },
            LdifAttr {
                name: "mail".into(),
                values: vec![RawValue::Text("a@x".into())],
            },
        ];
        let mutated = vec![
            LdifAttr {
                name: "cn".into(),
                values: vec![RawValue::Text("Alice".into())],
            },
            LdifAttr {
                name: "mail".into(),
                values: vec![RawValue::Text("b@x".into())],
            },
        ];
        let after_ldif = ldif::entry_to_ldif("cn=Alice,dc=x", &base);
        let records = [
            LdifRecord::Modify {
                dn: "cn=Alice,dc=x".into(),
                mods: vec![crate::models::AttrMod {
                    op: crate::models::AttrModOp::Replace,
                    name: "mail".into(),
                    values: vec![RawValue::Text("old@x".into())],
                }],
            },
            LdifRecord::Delete {
                dn: "cn=Alice,dc=x".into(),
            },
            LdifRecord::ModDn {
                dn: "cn=Alice,dc=x".into(),
                new_rdn: "cn=AliceOld".into(),
                delete_old_rdn: true,
                new_superior: None,
            },
        ];
        for rec in &records {
            assert!(verify_undo_snapshot(rec, Some(&base), None).is_err());
            assert!(verify_undo_snapshot(rec, Some(&mutated), Some(&after_ldif)).is_err());
            assert!(verify_undo_snapshot(rec, Some(&base), Some(&after_ldif)).is_ok());
        }
    }
}
