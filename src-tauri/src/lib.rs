pub mod ad_codec;
pub mod commands;
pub mod extensions;
pub mod import;
pub mod ldap;
pub mod ldif;
pub mod models;
pub mod mutate;
pub mod schema;
pub mod search;
pub mod storage;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .manage(ldap::SessionPool::new())
        .manage(search::SearchRegistry::new())
        .manage(commands::transfer::ImportPlans::default())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            app.manage(storage::AppStorage::open(&data_dir.join("dirlite.db"))?);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::connection::list_profiles,
            commands::connection::save_profile,
            commands::connection::delete_profile,
            commands::connection::test_connection,
            commands::connection::connect,
            commands::connection::disconnect,
            commands::connection::set_read_only,
            commands::browser::fetch_children,
            commands::browser::get_entry,
            commands::preview::preview_entry_ldif,
            commands::preview::preview_modify_ldif,
            commands::schema_info::get_schema_overview,
            commands::schema_info::get_class_schema,
            commands::schema_info::refresh_schema,
            commands::search::search_entries,
            commands::search::cancel_search,
            commands::search::list_saved_searches,
            commands::search::save_search,
            commands::search::delete_saved_search,
            commands::transfer::save_text_file,
            commands::editor::modify_entry,
            commands::editor::create_entry,
            commands::editor::build_child_dn,
            commands::editor::describe_dn,
            commands::editor::count_subtree,
            commands::editor::delete_entry,
            commands::editor::rename_entry,
            commands::transfer::export_ldif,
            commands::transfer::import_ldif_dry_run,
            commands::transfer::import_ldif_apply,
            commands::transfer::discard_import_plan,
            commands::editor::list_audit,
            commands::editor::undo_audit,
        ])
        .run(tauri::generate_context!())
        .expect("error while running DirLite");
}
