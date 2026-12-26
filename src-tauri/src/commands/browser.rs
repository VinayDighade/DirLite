use super::error::CmdResult;
use crate::ldap::SessionPool;
use crate::models::{LdapAttribute, PageResult};
use tauri::State;

#[tauri::command]
pub async fn fetch_children(
    pool: State<'_, SessionPool>,
    conn_id: String,
    parent_dn: String,
    cookie: Option<String>,
) -> CmdResult<PageResult> {
    Ok(pool.fetch_children(&conn_id, &parent_dn, cookie).await?)
}

#[tauri::command]
pub async fn get_entry(
    pool: State<'_, SessionPool>,
    conn_id: String,
    dn: String,
    include_operational: bool,
) -> CmdResult<Vec<LdapAttribute>> {
    Ok(pool.get_entry(&conn_id, &dn, include_operational).await?)
}
