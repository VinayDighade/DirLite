mod common;

use common::*;
use dirlite_lib::ldap::{DirError, SessionPool, split_rdn_components};
use dirlite_lib::models::{AttrMod, AttrModOp, RawValue};
use std::time::{Duration, Instant};

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn openldap_rootdse_discovery() {
    let (_pool, info) = connect(openldap_profile("p1-openldap", true)).await;
    assert!(
        info.naming_contexts
            .iter()
            .any(|n| n.eq_ignore_ascii_case(BASE_DN))
    );
    assert_eq!(info.roots, info.naming_contexts);
    assert!(info.subschema_dn.is_some());
    assert!(info.supports_paged_results);
    assert!(!info.is_active_directory);
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn custom_base_dn_overrides_roots() {
    let mut profile = openldap_profile("p1-base", true);
    profile.base_dn = Some(PEOPLE_DN.into());
    let (_pool, info) = connect(profile).await;
    assert_eq!(info.roots, vec![PEOPLE_DN.to_string()]);
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn fetch_children_lists_seeded_ous() {
    let (pool, _) = connect(openldap_profile("p1-tree", true)).await;
    let page = pool
        .fetch_children("p1-tree", BASE_DN, None)
        .await
        .expect("children");
    let people = page
        .nodes
        .iter()
        .find(|n| n.rdn.eq_ignore_ascii_case("ou=People"))
        .expect("ou=People listed");
    assert_eq!(people.icon_type, "ou");
    assert!(people.has_children);
    assert!(!people.is_referral);
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn escaped_comma_rdn_is_preserved() {
    let (pool, _) = connect(openldap_profile("p1-escape", true)).await;
    let page = pool
        .fetch_children("p1-escape", PEOPLE_DN, None)
        .await
        .expect("children");
    let jane = page
        .nodes
        .iter()
        .find(|n| {
            split_rdn_components(&n.rdn)
                .iter()
                .any(|(a, v)| a.eq_ignore_ascii_case("cn") && v == "Doe, Jane")
        })
        .expect("Jane listed with an escaped comma");
    assert_eq!(jane.icon_type, "user");
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn paged_children_cover_10k_entries() {
    ensure_bulk_entries().await;
    let (pool, _) = connect(openldap_profile("p1-paging", true)).await;
    let mut cookie = None;
    let mut total = 0usize;
    let mut pages = 0usize;
    loop {
        let page = pool
            .fetch_children("p1-paging", BULK_OU, cookie.clone())
            .await
            .expect("page");
        total += page.nodes.len();
        pages += 1;
        assert!(page.nodes.len() <= 500);
        if !page.has_more {
            break;
        }
        cookie = page.next_cookie;
        assert!(pages < 100, "paging never terminated");
    }
    assert_eq!(total, BULK_COUNT);
    assert!(pages >= BULK_COUNT / 500);
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn bind_dn_without_password_is_rejected() {
    let pool = SessionPool::new();
    let err = pool
        .connect(openldap_profile("p1-nopw", true), None)
        .await
        .unwrap_err();
    assert!(matches!(err, DirError::InvalidInput(_)));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn invalid_credentials_report_rc_49() {
    let pool = SessionPool::new();
    let err = pool
        .connect(openldap_profile("p1-badpw", true), Some("wrong".into()))
        .await
        .unwrap_err();
    assert_eq!(err.ldap_code(), Some(49));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn unreachable_host_fails_fast() {
    let mut profile = openldap_profile("p1-unreachable", true);
    profile.host = "10.255.255.1".into();
    profile.port = 389;
    let started = Instant::now();
    let result = SessionPool::new()
        .connect(profile, Some(PASSWORD.into()))
        .await;
    assert!(result.is_err());
    assert!(started.elapsed() < Duration::from_secs(15));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn auto_reconnect_after_connection_drop() {
    let (pool, _) = connect(openldap_profile("p1-reconnect", true)).await;
    let before = pool.get_session("p1-reconnect").expect("session");
    let mut handle = before.ldap.clone();
    handle.unbind().await.expect("unbind");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let page = pool
        .fetch_children("p1-reconnect", BASE_DN, None)
        .await
        .expect("transparent reconnect");
    assert!(!page.nodes.is_empty());
    let after = pool.get_session("p1-reconnect").expect("session");
    assert!(after.generation > before.generation);
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn read_only_profile_blocks_modify() {
    let (pool, _) = connect(openldap_profile("p1-ro", true)).await;
    let err = pool
        .modify_entry(
            "p1-ro",
            JOHN_DN,
            vec![AttrMod {
                op: AttrModOp::Replace,
                name: "mail".into(),
                values: vec![RawValue::Text("x@corp.local".into())],
            }],
        )
        .await
        .unwrap_err();
    assert!(matches!(err, DirError::ReadOnlyViolation(_)));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn protected_attribute_is_rejected() {
    let (pool, _) = connect(openldap_profile("p1-rw", false)).await;
    let err = pool
        .modify_entry(
            "p1-rw",
            JOHN_DN,
            vec![AttrMod {
                op: AttrModOp::Replace,
                name: "createTimestamp".into(),
                values: vec![RawValue::Text("20200101000000Z".into())],
            }],
        )
        .await
        .unwrap_err();
    assert!(matches!(err, DirError::ProtectedAttribute(_)));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn referral_entry_is_surfaced_without_chasing_or_panicking() {
    use ldap3::controls::RawControl;
    use std::collections::HashSet;
    use std::time::{SystemTime, UNIX_EPOCH};

    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let ou_name = format!("RefTest-{suffix}");
    let parent_dn = format!("ou={ou_name},{BASE_DN}");
    let child_dn = format!("ou=RemoteBranch,{parent_dn}");
    let ref_uri = "ldap://referral.invalid:389/ou=RemoteBranch,dc=remote,dc=example";

    let mut ldap = admin_ldap(OPENLDAP_PORT, OPENLDAP_ADMIN).await;
    ldap.add(
        &parent_dn,
        vec![
            ("objectClass", HashSet::from(["top", "organizationalUnit"])),
            ("ou", HashSet::from([ou_name.as_str()])),
        ],
    )
    .await
    .expect("add parent ou sent")
    .success()
    .expect("add parent ou ok");
    ldap.add(
        &child_dn,
        vec![
            (
                "objectClass",
                HashSet::from(["top", "referral", "extensibleObject"]),
            ),
            ("ou", HashSet::from(["RemoteBranch"])),
            ("ref", HashSet::from([ref_uri])),
        ],
    )
    .await
    .expect("add referral sent")
    .success()
    .expect("add referral ok");

    let conn_id = format!("p1-ref-{suffix}");
    let (pool, _) = connect(openldap_profile(&conn_id, false)).await;
    let res = pool.fetch_children(&conn_id, &parent_dn, None).await;

    let manage_dsait = RawControl {
        ctype: "2.16.840.1.113730.3.4.2".into(),
        crit: false,
        val: None,
    };
    let _ = ldap
        .with_controls(vec![manage_dsait])
        .delete(&child_dn)
        .await;
    let _ = ldap.delete(&parent_dn).await;
    let _ = ldap.unbind().await;

    let page = res.expect("fetch_children should succeed on referral container");
    assert!(
        page.nodes
            .iter()
            .any(|n| n.is_referral && !n.has_children && n.icon_type == "referral"),
        "expected a referral TreeNode, got: {:?}",
        page.nodes
    );
}
