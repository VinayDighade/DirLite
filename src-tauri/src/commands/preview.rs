use super::error::{CmdError, CmdResult};
use crate::ldif::{self, LdifError, LdifRecord};
use crate::models::{AttrMod, LdifAttr};

impl From<LdifError> for CmdError {
    fn from(err: LdifError) -> Self {
        Self::new("ldif", err.to_string())
    }
}

/// Renders the LDIF content record of an entry (pure; no network).
#[tauri::command]
pub async fn preview_entry_ldif(dn: String, attributes: Vec<LdifAttr>) -> CmdResult<String> {
    Ok(ldif::entry_to_ldif(&dn, &attributes))
}

/// Renders the `changetype: modify` record for pending edits (pure; no network).
#[tauri::command]
pub async fn preview_modify_ldif(dn: String, mods: Vec<AttrMod>) -> CmdResult<String> {
    Ok(ldif::record_to_ldif(&LdifRecord::Modify { dn, mods }))
}
