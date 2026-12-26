use super::error::{CmdError, CmdResult};
use crate::import::PlannedRecord;
use crate::ldap::{SessionPool, extract_first_rdn};
use crate::ldif;
use crate::models::{ApplyReport, ExportSummary, ImportPlanView, SearchScope};
use crate::mutate;
use crate::search::{self, ExportError};
use crate::storage::AppStorage;
use dashmap::DashMap;
use std::io::BufWriter;
use std::path::PathBuf;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

const MAX_IMPORT_BYTES: u64 = 50 * 1024 * 1024;

pub struct StoredPlan {
    conn_id: String,
    records: Vec<PlannedRecord>,
}

/// Dry-run plans kept server-side; apply executes only these records (Section 8.6).
#[derive(Default)]
pub struct ImportPlans(DashMap<String, StoredPlan>);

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
    std::fs::write(&path, content.as_bytes())?;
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
    let mut writer = BufWriter::new(std::fs::File::create(&path)?);
    let scope = if subtree {
        SearchScope::Subtree
    } else {
        SearchScope::Base
    };
    let count = search::export_ldif(&pool, &conn_id, &base_dn, scope, &mut writer).await?;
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
    let size = std::fs::metadata(&path)?.len();
    if size > MAX_IMPORT_BYTES {
        return Err(CmdError::new(
            "invalidInput",
            format!("The file is {size} bytes; the limit is {MAX_IMPORT_BYTES} bytes"),
        ));
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| CmdError::new("io", format!("Cannot read the file as UTF-8 text: {e}")))?;
    let records = ldif::parse(&text)?;
    let planned = mutate::plan_import(&pool, &conn_id, records).await?;
    let plan_id = uuid::Uuid::new_v4().to_string();
    let view = ImportPlanView {
        plan_id: plan_id.clone(),
        file_name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        conflict_count: planned.iter().filter(|p| p.view.conflict.is_some()).count(),
        records: planned.iter().map(|p| p.view.clone()).collect(),
    };
    plans.0.insert(
        plan_id,
        StoredPlan {
            conn_id,
            records: planned,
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
    let conflicts = plans
        .0
        .get(&plan_id)
        .map(|p| {
            p.records
                .iter()
                .filter(|r| r.view.conflict.is_some())
                .count()
        })
        .ok_or_else(|| {
            CmdError::new(
                "invalidInput",
                "This import plan has expired; run the dry run again",
            )
        })?;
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
    Ok(mutate::apply_plan(&pool, &storage, &plan.conn_id, plan.records, skip_conflicts).await?)
}

#[tauri::command]
pub async fn discard_import_plan(plans: State<'_, ImportPlans>, plan_id: String) -> CmdResult<()> {
    plans.0.remove(&plan_id);
    Ok(())
}
