fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            // Phase 1
            "list_profiles",
            "save_profile",
            "delete_profile",
            "test_connection",
            "connect",
            "disconnect",
            "set_read_only",
            "fetch_children",
            "get_entry",
            // Phase 2
            "preview_entry_ldif",
            "preview_modify_ldif",
            // Phase 3
            "get_schema_overview",
            "get_class_schema",
            "refresh_schema",
            // Phase 4
            "search_entries",
            "cancel_search",
            "list_saved_searches",
            "save_search",
            "delete_saved_search",
            "save_text_file",
            "modify_entry",
            "create_entry",
            "build_child_dn",
            "describe_dn",
            "count_subtree",
            "delete_entry",
            "rename_entry",
            "export_ldif",
            "import_ldif_dry_run",
            "import_ldif_apply",
            "discard_import_plan",
            "list_audit",
            "undo_audit",
        ]),
    ))
    .expect("failed to run tauri-build");
}
