use super::error::CmdResult;
use crate::ldap::SessionPool;
use crate::schema::{AttributeTypeDef, ObjectClassDef, ResolvedClassSchema};
use serde::Serialize;
use tauri::State;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaOverview {
    pub object_classes: Vec<ObjectClassDef>,
    pub attribute_types: Vec<AttributeTypeDef>,
}

fn overview(pool: &SessionPool, conn_id: &str) -> CmdResult<SchemaOverview> {
    let schema = pool.schema(conn_id)?;
    Ok(SchemaOverview {
        object_classes: schema.object_class_list(),
        attribute_types: schema.attribute_type_list(),
    })
}

#[tauri::command]
pub async fn get_schema_overview(
    pool: State<'_, SessionPool>,
    conn_id: String,
) -> CmdResult<SchemaOverview> {
    overview(&pool, &conn_id)
}

/// Effective MUST/MAY for a set of object classes, resolved across the whole SUP chain.
#[tauri::command]
pub async fn get_class_schema(
    pool: State<'_, SessionPool>,
    conn_id: String,
    object_classes: Vec<String>,
) -> CmdResult<ResolvedClassSchema> {
    Ok(pool
        .schema(&conn_id)?
        .resolve_effective_attributes(&object_classes))
}

#[tauri::command]
pub async fn refresh_schema(
    pool: State<'_, SessionPool>,
    conn_id: String,
) -> CmdResult<SchemaOverview> {
    pool.refresh_schema(&conn_id).await?;
    overview(&pool, &conn_id)
}
