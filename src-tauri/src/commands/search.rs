use super::error::{CmdError, CmdResult};
use crate::ldap::SessionPool;
use crate::models::{SavedSearch, SearchEvent, SearchRequest, SearchSummary};
use crate::search::{self, SearchRegistry};
use crate::storage::AppStorage;
use tauri::State;
use tauri::ipc::Channel;

/// Streams results over `on_event` in batches; resolves with the final summary.
#[tauri::command]
pub async fn search_entries(
    pool: State<'_, SessionPool>,
    registry: State<'_, SearchRegistry>,
    conn_id: String,
    search_id: String,
    request: SearchRequest,
    on_event: Channel<SearchEvent>,
) -> CmdResult<SearchSummary> {
    let (gen_id, token) = registry.register_with_gen(&search_id);
    let result = search::run_search(&pool, &conn_id, request, token, |event| {
        on_event.send(event).is_ok()
    })
    .await;
    registry.finish_gen(&search_id, gen_id);
    Ok(result?)
}

#[tauri::command]
pub async fn cancel_search(
    registry: State<'_, SearchRegistry>,
    search_id: String,
) -> CmdResult<bool> {
    Ok(registry.cancel(&search_id))
}

#[tauri::command]
pub async fn list_saved_searches(
    storage: State<'_, AppStorage>,
    conn_id: String,
) -> CmdResult<Vec<SavedSearch>> {
    Ok(storage.list_saved_searches(&conn_id)?)
}

#[tauri::command]
pub async fn save_search(
    storage: State<'_, AppStorage>,
    mut search: SavedSearch,
) -> CmdResult<SavedSearch> {
    if search.id.trim().is_empty() {
        search.id = uuid::Uuid::new_v4().to_string();
    }
    search.name = search.name.trim().to_string();
    if search.name.is_empty() || search.filter.trim().is_empty() {
        return Err(CmdError::new(
            "invalidInput",
            "A saved search needs a name and a filter",
        ));
    }
    storage.save_search(&search)?;
    Ok(search)
}

#[tauri::command]
pub async fn delete_saved_search(storage: State<'_, AppStorage>, id: String) -> CmdResult<()> {
    storage.delete_saved_search(&id)?;
    Ok(())
}
