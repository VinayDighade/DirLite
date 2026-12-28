use super::error::{CmdError, CmdResult};
use crate::import::{PlannedRecord, Snapshot};
use crate::ldap::{SessionPool, extract_first_rdn};
use crate::ldif;
use crate::models::{ApplyReport, ExportSummary, ImportPlanView, SearchScope};
use crate::mutate;
use crate::search::{self, ExportError};
use crate::storage::AppStorage;
use dashmap::DashMap;
use std::collections::HashMap;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

const MAX_IMPORT_BYTES: u64 = 50 * 1024 * 1024;
const PLAN_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 60);
const MAX_STORED_PLANS: usize = 16;

fn read_bounded_utf8(path: &Path, max_bytes: u64) -> CmdResult<String> {
    use std::io::Read;

    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(CmdError::new(
            "invalidInput",
            "Selected path is not a regular file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(CmdError::new(
            "invalidInput",
            format!("The file exceeds the {max_bytes} byte limit"),
        ));
    }
    String::from_utf8(bytes)
        .map_err(|e| CmdError::new("io", format!("Cannot read the file as UTF-8 text: {e}")))
}

fn staged_file(path: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    tempfile::NamedTempFile::new_in(parent)
}

fn publish_file(file: tempfile::NamedTempFile, path: &Path) -> std::io::Result<()> {
    file.persist(path).map(|_| ()).map_err(|err| err.error)
}

#[cfg(test)]
mod file_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn abandoned_output_preserves_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.ldif");
        std::fs::write(&path, "original").unwrap();
        {
            let mut staged = staged_file(&path).unwrap();
            staged.write_all(b"partial").unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
    }

    #[test]
    fn published_output_replaces_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("export.ldif");
        std::fs::write(&path, "original").unwrap();
        let mut staged = staged_file(&path).unwrap();
        staged.write_all(b"complete").unwrap();
        publish_file(staged, &path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"complete");
    }

    #[test]
    fn bounded_reader_enforces_limit_and_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let ok_path = dir.path().join("ok.ldif");
        std::fs::write(&ok_path, "dn: dc=example\n").unwrap();
        assert_eq!(read_bounded_utf8(&ok_path, 64).unwrap(), "dn: dc=example\n");

        let large_path = dir.path().join("large.ldif");
        std::fs::write(&large_path, vec![b'a'; 17]).unwrap();
        let err = read_bounded_utf8(&large_path, 16).unwrap_err();
        assert_eq!(err.kind, "invalidInput");

        let bad_utf8_path = dir.path().join("bad.ldif");
        std::fs::write(&bad_utf8_path, [0xffu8, 0xfe]).unwrap();
        let err = read_bounded_utf8(&bad_utf8_path, 16).unwrap_err();
        assert_eq!(err.kind, "io");
    }

    #[test]
    fn import_plans_evict_expired_and_cap_capacity() {
        let plans = ImportPlans::default();
        let expired_time = std::time::Instant::now() - PLAN_TTL - std::time::Duration::from_secs(1);
        plans.insert_bounded(
            "expired".into(),
            StoredPlan {
                conn_id: "c1".into(),
                records: Vec::new(),
                snapshots: HashMap::new(),
                created_at: expired_time,
            },
        );
        let base =
            std::time::Instant::now() - std::time::Duration::from_secs(MAX_STORED_PLANS as u64 + 5);
        for i in 0..=MAX_STORED_PLANS {
            plans.insert_bounded(
                format!("p{i}"),
                StoredPlan {
                    conn_id: "c1".into(),
                    records: Vec::new(),
                    snapshots: HashMap::new(),
                    created_at: base + std::time::Duration::from_secs(i as u64),
                },
            );
        }
        assert!(plans.0.get("expired").is_none());
        assert!(plans.0.get("p0").is_none());
        assert_eq!(plans.0.len(), MAX_STORED_PLANS);
        assert!(plans.0.get(&format!("p{MAX_STORED_PLANS}")).is_some());
    }
}

pub struct StoredPlan {
    conn_id: String,
    records: Vec<PlannedRecord>,
    snapshots: HashMap<String, Option<Snapshot>>,
    created_at: std::time::Instant,
}

/// Dry-run plans kept server-side; apply executes only these records (Section 8.6).
#[derive(Default)]
pub struct ImportPlans(DashMap<String, StoredPlan>);

impl ImportPlans {
    fn insert_bounded(&self, plan_id: String, plan: StoredPlan) {
        let expired: Vec<String> = self
            .0
            .iter()
            .filter(|entry| entry.value().created_at.elapsed() > PLAN_TTL)
            .map(|entry| entry.key().clone())
            .collect();
        for key in expired {
            self.0.remove(&key);
        }
        while self.0.len() >= MAX_STORED_PLANS {
            let oldest = self
                .0
                .iter()
                .min_by_key(|entry| entry.value().created_at)
                .map(|entry| entry.key().clone());
            match oldest {
                Some(key) => {
                    self.0.remove(&key);
                }
                None => break,
            }
        }
        self.0.insert(plan_id, plan);
    }
}

impl From<ExportError> for CmdError {
    fn from(err: ExportError) -> Self {
        match err {
            ExportError::Dir(e) => e.into(),
            ExportError::Io(e) => e.into(),
        }
    }
}

async fn pick_save_path(
    app: &AppHandle,
    default_name: &str,
    filter_name: &str,
    extensions: &[&str],
) -> CmdResult<Option<PathBuf>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(default_name)
        .add_filter(filter_name, extensions)
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    let picked = rx
        .await
        .map_err(|_| CmdError::new("dialog", "The file dialog closed unexpectedly"))?;
    picked
        .map(|p| {
            p.into_path()
                .map_err(|e| CmdError::new("dialog", e.to_string()))
        })
        .transpose()
}

async fn pick_open_path(
    app: &AppHandle,
    filter_name: &str,
    extensions: &[&str],
) -> CmdResult<Option<PathBuf>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter(filter_name, extensions)
        .pick_file(move |path| {
            let _ = tx.send(path);
        });
    let picked = rx
        .await
        .map_err(|_| CmdError::new("dialog", "The file dialog closed unexpectedly"))?;
    picked
        .map(|p| {
            p.into_path()
                .map_err(|e| CmdError::new("dialog", e.to_string()))
        })
        .transpose()
}

/// Saves text produced by the UI (CSV/JSON/LDIF) to a path chosen in a Rust-side dialog.
#[tauri::command]
pub async fn save_text_file(
    app: AppHandle,
    default_name: String,
    content: String,
    kind: String,
) -> CmdResult<Option<String>> {
    let (label, extension) = match kind.as_str() {
        "csv" => ("CSV", "csv"),
        "json" => ("JSON", "json"),
        "ldif" => ("LDIF", "ldif"),
        _ => return Err(CmdError::new("invalidInput", "Unsupported file type")),
    };
    let Some(path) = pick_save_path(&app, &default_name, label, &[extension]).await? else {
        return Ok(None);
    };
    let mut file = staged_file(&path)?;
    std::io::Write::write_all(&mut file, content.as_bytes())?;
    publish_file(file, &path)?;
    Ok(Some(path.display().to_string()))
}

/// Streams an entry (or subtree) to an LDIF file; operational attributes are stripped.
#[tauri::command]
pub async fn export_ldif(
    app: AppHandle,
    pool: State<'_, SessionPool>,
    conn_id: String,
    base_dn: String,
    subtree: bool,
) -> CmdResult<Option<ExportSummary>> {
    let default_name = format!(
        "{}.ldif",
        extract_first_rdn(&base_dn).replace(['=', ',', '\\', '/', ' ', '+'], "_")
    );
    let Some(path) = pick_save_path(&app, &default_name, "LDIF", &["ldif"]).await? else {
        return Ok(None);
    };
    let mut file = staged_file(&path)?;
    let scope = if subtree {
        SearchScope::Subtree
    } else {
        SearchScope::Base
    };
    let count = {
        let mut writer = BufWriter::new(file.as_file_mut());
        search::export_ldif(&pool, &conn_id, &base_dn, scope, &mut writer).await?
    };
    publish_file(file, &path)?;
    Ok(Some(ExportSummary {
        path: path.display().to_string(),
        count,
    }))
}

/// Parses a user-picked LDIF file and plans it against the live directory (no writes).
#[tauri::command]
pub async fn import_ldif_dry_run(
    app: AppHandle,
    pool: State<'_, SessionPool>,
    plans: State<'_, ImportPlans>,
    conn_id: String,
) -> CmdResult<Option<ImportPlanView>> {
    let Some(path) = pick_open_path(&app, "LDIF", &["ldif", "txt"]).await? else {
        return Ok(None);
    };
    let text = read_bounded_utf8(&path, MAX_IMPORT_BYTES)?;
    let records = ldif::parse(&text)?;
    let planned = mutate::plan_import_with_snapshots(&pool, &conn_id, records).await?;
    let plan_id = uuid::Uuid::new_v4().to_string();
    let view = ImportPlanView {
        plan_id: plan_id.clone(),
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        conflict_count: planned
            .records
            .iter()
            .filter(|p| p.view.conflict.is_some())
            .count(),
        records: planned.records.iter().map(|p| p.view.clone()).collect(),
    };
    plans.insert_bounded(
        plan_id,
        StoredPlan {
            conn_id,
            records: planned.records,
            snapshots: planned.snapshots,
            created_at: std::time::Instant::now(),
        },
    );
    Ok(Some(view))
}

/// Applies a stored dry-run plan.
#[tauri::command]
pub async fn import_ldif_apply(
    pool: State<'_, SessionPool>,
    storage: State<'_, AppStorage>,
    plans: State<'_, ImportPlans>,
    plan_id: String,
    skip_conflicts: bool,
) -> CmdResult<ApplyReport> {
    let (expired, conflicts, conn_id) = plans
        .0
        .get(&plan_id)
        .map(|p| {
            let expired = p.created_at.elapsed() > PLAN_TTL;
            let conflicts = p
                .records
                .iter()
                .filter(|r| r.view.conflict.is_some())
                .count();
            (expired, conflicts, p.conn_id.clone())
        })
        .ok_or_else(|| {
            CmdError::new(
                "invalidInput",
                "This import plan has expired; run the dry run again",
            )
        })?;
    if expired {
        plans.0.remove(&plan_id);
        return Err(CmdError::new(
            "invalidInput",
            "This import plan has expired; run the dry run again",
        ));
    }
    pool.ensure_writable(&conn_id)?;
    if conflicts > 0 && !skip_conflicts {
        return Err(CmdError::new(
            "invalidInput",
            format!(
                "{conflicts} record(s) have conflicts; enable 'Skip conflicting records' or fix the LDIF"
            ),
        ));
    }
    let Some((_, plan)) = plans.0.remove(&plan_id) else {
        return Err(CmdError::new(
            "invalidInput",
            "This import plan has expired; run the dry run again",
        ));
    };
    Ok(mutate::apply_plan_with_snapshots(
        &pool,
        &storage,
        &plan.conn_id,
        plan.records,
        Some(plan.snapshots),
        skip_conflicts,
    )
    .await?)
}

#[tauri::command]
pub async fn discard_import_plan(plans: State<'_, ImportPlans>, plan_id: String) -> CmdResult<()> {
    plans.0.remove(&plan_id);
    Ok(())
}
