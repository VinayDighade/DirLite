mod common;

use common::*;
use dirlite_lib::ldap::{DirError, SessionPool, build_rdn};
use dirlite_lib::ldif::{self, LdifRecord};
use dirlite_lib::models::{
    AttrMod, AttrModOp, LdifAttr, RawValue, SearchEvent, SearchRequest, SearchScope,
};
use dirlite_lib::mutate::{self, ChangeError};
use dirlite_lib::search;
use dirlite_lib::storage::AppStorage;
use std::path::Path;
use tokio_util::sync::CancellationToken;

const SANDBOX: &str = "ou=Sandbox,dc=corp,dc=local";

fn text(s: &str) -> RawValue {
    RawValue::Text(s.to_string())
}

fn person() -> Vec<LdifAttr> {
    vec![
        LdifAttr {
            name: "objectClass".into(),
            values: vec![text("inetOrgPerson")],
        },
        LdifAttr {
            name: "sn".into(),
            values: vec![text("Tester")],
        },
    ]
}

fn ou() -> Vec<LdifAttr> {
    vec![LdifAttr {
        name: "objectClass".into(),
        values: vec![text("organizationalUnit")],
    }]
}

/// Writable OpenLDAP session with a clean `ou=Sandbox` and an in-memory audit store.
async fn fresh_sandbox(id: &str) -> (SessionPool, AppStorage) {
    let (pool, _) = connect(openldap_profile(id, false)).await;
    if let Ok(dns) = pool.list_subtree_dns(id, SANDBOX).await {
        for dn in dns {
            let _ = pool.delete_single(id, &dn).await;
        }
    }
    pool.create_entry(id, SANDBOX, ou()).await.expect("sandbox");
    (
        pool,
        AppStorage::open(Path::new(":memory:")).expect("storage"),
    )
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn crud_lifecycle_with_escaped_rdns() {
    let id = "p4-crud";
    let (pool, storage) = fresh_sandbox(id).await;
    let dn = format!("{},{SANDBOX}", build_rdn("cn", "Roe, Rick #1").unwrap());

    mutate::execute_with_audit(
        &pool,
        &storage,
        id,
        &LdifRecord::Add {
            dn: dn.clone(),
            attrs: person(),
        },
        None,
        true,
    )
    .await
    .expect("add");
    let attrs = pool.get_entry(id, &dn, false).await.expect("read");
    assert!(attrs.iter().any(|a| a.name.eq_ignore_ascii_case("cn")
        && a.values.iter().any(|v| v.raw == text("Roe, Rick #1"))));

    let modify = LdifRecord::Modify {
        dn: dn.clone(),
        mods: vec![AttrMod {
            op: AttrModOp::Replace,
            name: "mail".into(),
            values: vec![text("rick@corp.local")],
        }],
    };
    mutate::execute_with_audit(&pool, &storage, id, &modify, None, true)
        .await
        .expect("modify");

    let renamed = pool
        .rename_entry(id, &dn, &build_rdn("cn", "Rick+Roe").unwrap(), true, None)
        .await
        .expect("rename");
    assert!(renamed.starts_with("cn=Rick\\2bRoe,"));
    assert!(pool.read_snapshot(id, &renamed).await.unwrap().is_some());
    assert!(pool.read_snapshot(id, &dn).await.unwrap().is_none());

    let moved = pool
        .rename_entry(
            id,
            &renamed,
            &build_rdn("cn", "Rick+Roe").unwrap(),
            true,
            Some(GROUPS_DN),
        )
        .await
        .expect("move");
    assert!(moved.ends_with(GROUPS_DN));
    pool.delete_single(id, &moved).await.expect("delete");

    let audits = storage.recent_audits(id, 10).unwrap();
    assert_eq!(audits.len(), 2);
    assert!(audits.iter().all(|a| a.undo_available));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn read_only_lock_blocks_every_write() {
    let id = "p4-ro";
    let (pool, _) = connect(openldap_profile(id, true)).await;
    let storage = AppStorage::open(Path::new(":memory:")).unwrap();
    assert!(matches!(
        pool.create_entry(id, "cn=x,dc=corp,dc=local", person())
            .await,
        Err(DirError::ReadOnlyViolation(_))
    ));
    assert!(matches!(
        pool.delete_single(id, JOHN_DN).await,
        Err(DirError::ReadOnlyViolation(_))
    ));
    assert!(matches!(
        pool.rename_entry(id, JOHN_DN, "cn=Johnny", true, None)
            .await,
        Err(DirError::ReadOnlyViolation(_))
    ));
    assert!(matches!(
        mutate::delete_with_audit(&pool, &storage, id, JOHN_DN, 1).await,
        Err(ChangeError::Dir(DirError::ReadOnlyViolation(_)))
    ));
    assert!(matches!(
        mutate::undo_audit(&pool, &storage, id, 1).await,
        Err(ChangeError::Dir(DirError::ReadOnlyViolation(_)))
    ));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn recursive_delete_is_deepest_first_and_guarded() {
    let id = "p4-tree";
    let (pool, storage) = fresh_sandbox(id).await;
    let l1 = format!("ou=L1,{SANDBOX}");
    let l2 = format!("ou=L2,{l1}");
    let leaf = format!("cn=leaf,{l2}");
    pool.create_entry(id, &l1, ou()).await.unwrap();
    pool.create_entry(id, &l2, ou()).await.unwrap();
    pool.create_entry(id, &leaf, person()).await.unwrap();

    let dns = pool.list_subtree_dns(id, &l1).await.unwrap();
    assert_eq!(dns.len(), 3);
    assert!(dns[0].starts_with("cn=leaf"));

    assert!(matches!(
        mutate::delete_with_audit(&pool, &storage, id, &l1, 2).await,
        Err(ChangeError::Dir(DirError::InvalidInput(_)))
    ));
    assert_eq!(
        mutate::delete_with_audit(&pool, &storage, id, &l1, 3)
            .await
            .unwrap(),
        3
    );
    assert!(pool.read_snapshot(id, &l1).await.unwrap().is_none());
    assert_eq!(storage.recent_audits(id, 10).unwrap().len(), 3);
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn search_streams_limits_cancels_and_validates() {
    ensure_bulk_entries().await;
    let id = "p4-search";
    let (pool, _) = connect(openldap_profile(id, true)).await;

    let mut hits = 0usize;
    let mut done = false;
    let summary = search::run_search(
        &pool,
        id,
        SearchRequest {
            base_dn: BASE_DN.into(),
            scope: SearchScope::Subtree,
            filter: "(&(objectClass=inetOrgPerson)(cn=Doe*))".into(),
            attributes: vec!["cn".into(), "mail".into()],
            max_results: 100,
        },
        CancellationToken::new(),
        |event| {
            match event {
                SearchEvent::Batch { hits: batch } => hits += batch.len(),
                SearchEvent::Done { .. } => done = true,
            }
            true
        },
    )
    .await
    .expect("search");
    assert_eq!(summary.count, 1);
    assert_eq!(hits, 1);
    assert!(done);

    let limited = search::run_search(
        &pool,
        id,
        SearchRequest {
            base_dn: BULK_OU.into(),
            scope: SearchScope::OneLevel,
            filter: "(objectClass=inetOrgPerson)".into(),
            attributes: vec!["cn".into()],
            max_results: 25,
        },
        CancellationToken::new(),
        |_| true,
    )
    .await
    .expect("limited search");
    assert_eq!(limited.count, 25);
    assert!(limited.truncated);

    let token = CancellationToken::new();
    token.cancel();
    let cancelled = search::run_search(
        &pool,
        id,
        SearchRequest {
            base_dn: BULK_OU.into(),
            scope: SearchScope::OneLevel,
            filter: "(objectClass=*)".into(),
            attributes: vec![],
            max_results: 10_000,
        },
        token,
        |_| true,
    )
    .await
    .expect("cancelled search");
    assert!(cancelled.cancelled);

    let invalid = search::run_search(
        &pool,
        id,
        SearchRequest {
            base_dn: BASE_DN.into(),
            scope: SearchScope::Subtree,
            filter: "(cn=".into(),
            attributes: vec![],
            max_results: 10,
        },
        CancellationToken::new(),
        |_| true,
    )
    .await;
    assert!(matches!(
        invalid,
        Err(DirError::Ldap(ldap3::LdapError::FilterParsing))
    ));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn ldif_dry_run_apply_and_undo() {
    let id = "p4-ldif";
    let (pool, storage) = fresh_sandbox(id).await;
    let imp = format!("cn=Imp1,{SANDBOX}");
    let doc = format!(
        "version: 1\n\ndn: {imp}\nobjectClass: inetOrgPerson\ncn: Imp1\nsn: One\n\ndn: {imp}\nchangetype: modify\nadd: mail\nmail: imp1@corp.local\n-\n\ndn: {JOHN_DN}\nchangetype: add\nobjectClass: inetOrgPerson\ncn: John Roe\nsn: Roe\n"
    );
    let plan = mutate::plan_import(&pool, id, ldif::parse(&doc).unwrap())
        .await
        .expect("dry run");
    assert_eq!(plan.len(), 3);
    assert!(plan[0].view.conflict.is_none());
    assert!(plan[1].view.conflict.is_none());
    assert_eq!(
        plan[2].view.conflict.as_deref(),
        Some("Entry already exists")
    );
    assert!(
        pool.read_snapshot(id, &imp).await.unwrap().is_none(),
        "dry run must not write"
    );

    assert!(matches!(
        mutate::apply_plan(&pool, &storage, id, plan.clone(), false).await,
        Err(ChangeError::Dir(DirError::InvalidInput(_)))
    ));
    let report = mutate::apply_plan(&pool, &storage, id, plan, true)
        .await
        .expect("apply");
    assert_eq!(report.applied, 2);
    assert_eq!(report.skipped, 1);
    assert!(report.failed.is_none());

    let modify_audit = report.audit_ids[1];
    mutate::undo_audit(&pool, &storage, id, modify_audit)
        .await
        .expect("undo modify");
    let snapshot = pool
        .read_snapshot(id, &imp)
        .await
        .unwrap()
        .expect("entry still exists");
    assert!(!snapshot.iter().any(|a| a.name.eq_ignore_ascii_case("mail")));
    assert!(
        mutate::undo_audit(&pool, &storage, id, modify_audit)
            .await
            .is_err()
    );

    let add_audit = report.audit_ids[0];
    mutate::undo_audit(&pool, &storage, id, add_audit)
        .await
        .expect("undo add");
    assert!(pool.read_snapshot(id, &imp).await.unwrap().is_none());
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn export_subtree_strips_operational_and_roundtrips() {
    let id = "p4-export";
    let (pool, _) = connect(openldap_profile(id, true)).await;
    let mut buffer: Vec<u8> = Vec::new();
    let count = search::export_ldif(&pool, id, PEOPLE_DN, SearchScope::Subtree, &mut buffer)
        .await
        .expect("export");
    let text = String::from_utf8(buffer).unwrap();
    assert!(text.starts_with("version: 1\n\n"));
    let records = ldif::parse(&text).unwrap();
    assert_eq!(records.len(), count);
    assert!(count >= 3);
    let lower = text.to_ascii_lowercase();
    assert!(!lower.contains("createtimestamp"));
    assert!(!lower.contains("entryuuid"));
}
